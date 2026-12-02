const {
  students,
  records,
  activeDates,
  Batches,
  getPhotosBucket,
} = require("../Schema.js");
const axios = require("axios");
const FormData = require("form-data");
const { schoolHour, startOfSchoolDay } = require("../schoolTime.js");
const { detectImage } = require("../validateImage.js");

const FACE_API_URL = process.env.FACE_API_URL || "http://localhost:5004";

const checkRoll = async (req, res) => {
  try {
    const { rollNumber } = req.query;
    console.log(rollNumber);
    if (!rollNumber) {
      return res
        .status(400)
        .json({ error: "rollNumber is required in query." });
    }

    // Find the student with the given roll number
    const student = await students.findOne({ rollNumber });

    if (!student) {
      return res.status(404).json({ error: "Student not found." });
    }

    // Get today's date
    // School wall clock, not server-local: the day boundary must match
    // what activateToday stored.
    const today = startOfSchoolDay();

    const activeDate = await activeDates.findOne({
      date: today,
      batch: student.batch,
      class: student.class,
    });

    if (!activeDate) {
      return res
        .status(404)
        .json({ error: "No active date found for the student." });
    }

    // Return success if all checks pass
    return res.status(200).json({ success: true });
  } catch (error) {
    console.error(error);
    return res.status(500).json({ error: "An unexpected error occurred." });
  }
};

const compareStudentPhoto = async (req, res) => {
  try {
    // Get the roll number and uploaded photo
    const { rollNumber } = req.body;
    const image1 = req.files?.photo; // express-fileupload provides this

    if (!rollNumber || !image1) {
      return res.status(400).json({
        message: "Roll number and photo are required",
      });
    }

    // Over-limit uploads arrive truncated: reject with 413 rather than
    // forwarding a corrupt file to the face service.
    if (image1.truncated) {
      return res.status(413).json({
        message: "File size limit exceeded (max 10MB)",
      });
    }

    // The kiosk capture must be a real image too: garbage forwarded to the
    // face service burns CPU and can never match. Forward the sniffed type,
    // not the client-supplied one.
    const mime1 = detectImage(image1.data);
    if (!mime1) {
      return res.status(400).json({
        message:
          "Photo must be a JPEG, PNG, GIF, or WebP image of at least 100 bytes",
      });
    }

    // Guard storage before any DB read: with no usable connection the
    // lookups below would buffer-then-throw (500) instead of failing fast.
    // The handle is re-resolved just before the GridFS read below: the
    // connection may have dropped and reconnected across the awaits, which
    // would leave this handle pointing at the closed db.
    if (!getPhotosBucket()) {
      return res.status(503).json({ message: "Photo storage unavailable" });
    }

    // Find student by roll number
    const student = await students.findOne({ rollNumber });
    if (!student || !student.photo) {
      return res.status(404).json({
        message: "Student or student photo not found",
      });
    }

    // Attendance is only marked on days an admin has activated for this
    // batch/class. checkRoll() enforces the same rule for the UI flow; this
    // check keeps direct /admin/compare calls from bypassing it.
    // School wall clock, matching activateToday's stored dates.
    const today = startOfSchoolDay();
    const activeDate = await activeDates.findOne({
      date: today,
      batch: student.batch,
      class: student.class,
    });
    if (!activeDate) {
      return res.status(404).json({
        message: "No active date found for the student.",
      });
    }

    // Read the enrolled photo straight from GridFS instead of an HTTP
    // self-call: fewer failure hops and no dependency on the server's own
    // listening socket on the check-in path.
    let image2Data;
    let image2ContentType;
    try {
      // Re-resolved just before use (not reused from the early guard): the
      // connection may have dropped and reconnected across the awaits
      // above, and only a fresh handle is guaranteed live.
      const bucket = getPhotosBucket();
      if (!bucket) {
        return res.status(503).json({ message: "Photo storage unavailable" });
      }
      const storedFile = await bucket.find({ _id: student.photo }).next();
      if (!storedFile) {
        return res.status(404).json({
          message: "Student photo not found",
        });
      }
      // Cap the pre-validation legacy tail: validate before buffering the
      // whole file so a huge stored row cannot OOM the server.
      if (storedFile.length > 10 * 1024 * 1024) {
        return res.status(400).json({
          message:
            "Enrolled photo exceeds size limit; please re-enrol the student",
        });
      }
      image2ContentType = storedFile.contentType || image2ContentType;
      const chunks = [];
      await new Promise((resolve, reject) => {
        bucket
          .openDownloadStream(student.photo)
          .on("data", (chunk) => chunks.push(chunk))
          .on("error", reject)
          .on("end", resolve);
      });
      image2Data = Buffer.concat(chunks);
      // Rows written before upload validation can hold non-image bytes;
      // never forward those to the face service — fail fast instead, and
      // forward the sniffed type rather than the stored client-supplied one.
      image2ContentType = detectImage(image2Data);
      if (!image2ContentType) {
        return res.status(400).json({
          message:
            "Enrolled photo is not a valid image; please re-enrol the student",
        });
      }
    } catch (gridError) {
      console.error("Error reading enrolled photo:", gridError);
      return res.status(500).json({
        message: "Error reading enrolled photo",
        error: gridError.message,
      });
    }

    // Create FormData instance
    const formData = new FormData();

    // Append image1 (the uploaded file)
    formData.append("image1", image1.data, {
      filename: image1.name,
      contentType: mime1,
    });

    // Append image2 (the retrieved photo)
    formData.append("image2", image2Data, {
      filename: "stored-photo.jpg",
      contentType: image2ContentType,
    });

    // Send both photos to Flask endpoint
    const flaskResponse = await axios.post(`${FACE_API_URL}/compare`, formData, {
      headers: {
        ...formData.getHeaders(),
      },
      // Flask returns 400/500 with a JSON error body; read it instead of
      // letting axios turn it into a generic exception.
      validateStatus: () => true,
    });

    if (!flaskResponse.data.success) {
      return res.status(400).json({
        message: flaskResponse.data.error || "Face comparison failed",
      });
    }
    console.log(flaskResponse.data);

    // Get current date and time on the school wall clock: the 12:00
    // check-in/check-out rule must follow school time, not server time.
    const now = new Date();
    const currentHour = schoolHour(now);
    const currentDate = startOfSchoolDay(now);

    // Check for existing record for today
    const existingRecord = await records.findOne({
      student: student._id,
      date: currentDate,
    });

    // Check if it's before or after 12:00
    if (currentHour < 12) {
      // Check for duplicate check-in
      if (existingRecord && existingRecord.inTime) {
        return res.status(400).json({
          message: "Already checked in for today",
          inTime: existingRecord.inTime,
        });
      }

      // Create new attendance record. The unique (student, date) index is
      // the backstop for simultaneous scans; surface the lost race as the
      // same friendly duplicate message rather than a 500.
      const newRecord = new records({
        student: student._id,
        batch: student.batch,
        date: currentDate,
        inTime: now,
      });
      try {
        await newRecord.save();
      } catch (saveError) {
        if (saveError.code === 11000) {
          const raced = await records.findOne({
            student: student._id,
            date: currentDate,
          });
          return res.status(400).json({
            message: "Already checked in for today",
            inTime: raced?.inTime,
          });
        }
        throw saveError;
      }

      return res.json({
        ...flaskResponse.data,
        message: "Attendance marked successfully",
        inTime: now,
      });
    } else {
      // Check if record exists
      if (!existingRecord) {
        return res.status(400).json({
          message: "No check-in record found for today",
        });
      }

      // Check for duplicate check-out
      if (existingRecord.outTime) {
        return res.status(400).json({
          message: "Already checked out for today",
          outTime: existingRecord.outTime,
        });
      }

      // Calculate hours difference
      const hoursDiff = (now - existingRecord.inTime) / (1000 * 60 * 60);

      if (hoursDiff < 6) {
        const remainingHours = Math.ceil(6 - hoursDiff);
        const remainingMinutes = Math.ceil((6 - hoursDiff) * 60);
        return res.status(400).json({
          message: `Wait for another ${remainingHours} hours and ${remainingMinutes % 60} minutes before checking out`,
        });
      }

      // Update record with out time
      existingRecord.outTime = now;
      await existingRecord.save();

      // Increment present days and update percentage
      const batch = await Batches.findById(student.batch);

      // Get total active days
      const totalActiveDays = await activeDates.countDocuments({
        batch: student.batch,
        year: batch.year,
        class: student.class,
      });

      // Update student record
      const updatedStudent = await students.findByIdAndUpdate(
        student._id,
        {
          $inc: { noOfPresentDays: 1 },
          $set: {
            percentage: ((student.noOfPresentDays + 1) / totalActiveDays) * 100,
          },
        },
        { returnDocument: "after" },
      );

      return res.json({
        ...flaskResponse.data,
        message: "Checkout successful",
        attendance: updatedStudent.percentage,
        outTime: now,
      });
    }
  } catch (error) {
    console.error("Error in photo comparison:", error);
    return res.status(500).json({
      message: "Error processing photo comparison",
      error: error.message,
    });
  }
};

module.exports = {
  checkRoll,
  compareStudentPhoto,
};
