const {
  students,
  records,
  activeDates,
  Batches,
  classes,
} = require("../Schema.js");
const mongoose = require("mongoose");
const moment = require("moment"); // To handle date calculations, if needed for active days
const { detectImage } = require("../validateImage.js");

// Resolve the GridFS bucket from the live connection on every use: a
// module-level handle pinned at first connect goes stale on reconnect,
// and requests before the connection opens would throw TypeError.
function getBucket() {
  const db = mongoose.connection.db;
  if (!db) {
    return null;
  }
  return new mongoose.mongo.GridFSBucket(db, {
    bucketName: "photos",
  });
}

const getStudents = async (req, res) => {
  try {
    // Destructure the query parameters for search criteria and count
    const { batch_id, class_id, count, search } = req.query;

    // Build the filter query dynamically
    let filter = {};

    if (batch_id) {
      filter.batch = batch_id;
    }
    if (class_id) {
      filter.class = class_id;
    }

    // Add search criteria for studentName or rollNumber
    if (search) {
      filter.$or = [
        { studentName: { $regex: search, $options: "i" } }, // Case-insensitive search in studentName
        { rollNumber: { $regex: search, $options: "i" } }, // Case-insensitive search in rollNumber
      ];
    }

    // Set default count (limit) if no count is provided
    const limit = count ? parseInt(count) : 10; // default to 10 students if no count specified

    // Query the students collection based on filters and pagination (limit)
    const studentList = await students
      .find(filter)
      .limit(limit)
      .select("studentName rollNumber percentage");

    // Handle case when no students are found
    if (studentList.length === 0) {
      return res
        .status(404)
        .json({ message: "No students found matching the criteria." });
    }

    // Map the result to only include the necessary fields
    const result = studentList.map((student) => ({
      student_id: student._id,
      studentName: student.studentName,
      rollNumber: student.rollNumber,
      percentage: student.percentage,
    }));

    // Return the result
    res.status(200).json(result);
  } catch (error) {
    console.error(error);
    res.status(500).json({ message: "Unable to fetch student data." });
  }
};

const addStudent = async (req, res) => {
  const { classId, batchId, rollNumber, studentName } = req.body;

  if (!classId || !rollNumber || !studentName) {
    return res.status(400).json({
      message: "class _id, roll number, and student name are required",
    });
  }

  if (!req.files || !req.files.photo) {
    return res.status(400).json({
      message: "Photo is required",
    });
  }

  // Over-limit uploads arrive truncated: reject with 413 rather than
  // storing or forwarding a corrupt file.
  if (req.files.photo.truncated) {
    return res.status(413).json({
      message: "File size limit exceeded (max 10MB)",
    });
  }

  // Never trust the client-supplied MIME type: accept only buffers whose
  // magic bytes match a supported image format and that clear the MIN_BYTES
  // floor (no real enrolment photo is smaller; tiny header-valid buffers
  // would only fail later in Flask). Store the detected type.
  const detectedMime = detectImage(req.files.photo.data);
  if (!detectedMime) {
    return res.status(400).json({
      message:
        "Photo must be a JPEG, PNG, GIF, or WebP image of at least 100 bytes",
    });
  }

  let uploadedFileId = null;

  const bucket = getBucket();
  if (!bucket) {
    return res.status(503).json({ message: "Photo storage unavailable" });
  }

  try {
    // Create a unique filename using rollNumber and timestamp
    const filename = `${rollNumber}-${Date.now()}`;

    // Create upload stream
    const uploadStream = bucket.openUploadStream(filename, {
      contentType: detectedMime,
    });

    // Get the file id
    uploadedFileId = uploadStream.id;

    // Convert buffer to stream and pipe to GridFS
    const bufferStream = require("stream").Readable.from(req.files.photo.data);

    // Wait for the upload to complete
    await new Promise((resolve, reject) => {
      bufferStream.pipe(uploadStream).on("error", reject).on("finish", resolve);
    });

    // Create new student with the file ID
    const newStudent = new students({
      class: classId,
      batch: batchId,
      rollNumber,
      studentName,
      photo: uploadedFileId,
      percentage: 0,
      noOfPresentDays: 0,
    });

    // Save the student
    const savedStudent = await newStudent.save();

    res.status(201).json({
      message: "Student added successfully",
      student: savedStudent,
    });
  } catch (error) {
    // If an error occurs and we have already started uploading the file,
    // clean it up
    if (uploadedFileId) {
      try {
        await bucket.delete(uploadedFileId);
      } catch (deleteError) {
        console.error("Error deleting file:", deleteError);
      }
    }
    console.log(error);

    res.status(500).json({
      message: "Error adding student",
      error: error.message,
    });
  }
};

// Helper function to get photo
const getStudentPhoto = async (req, res) => {
  try {
    if (!mongoose.Types.ObjectId.isValid(req.params.photoId)) {
      return res.status(400).json({ message: "Invalid photo id" });
    }
    const photoId = new mongoose.Types.ObjectId(req.params.photoId);

    const bucket = getBucket();
    if (!bucket) {
      return res.status(503).json({ message: "Photo storage unavailable" });
    }

    // Look the file up first: opening a download stream for a missing id
    // leaves an errored stream with no listener, which throws.
    const file = await bucket.find({ _id: photoId }).next();
    if (!file) {
      return res.status(404).json({ message: "Photo not found" });
    }

    // Cap legacy oversized rows: this public route must not stream
    // unbounded bytes. New enrolments are capped at 10MB on upload, so
    // anything larger is not a usable photo — refuse, don't serve.
    if (file.length > 10 * 1024 * 1024) {
      return res.status(400).json({
        message: "Stored photo exceeds size limit; please re-enrol the student",
      });
    }

    // Serve the sniffed bytes, not the stored content type: rows written
    // before upload validation carry the client-supplied type verbatim, so
    // a legacy { contentType: "image/jpeg", bytes: <ELF> } row must not be
    // served as an image. One header-only ranged read (256 bytes, above
    // the MIN_BYTES floor so valid photos are recognised), then the single
    // full download stream below — no double cursors.
    let contentType = "application/octet-stream";
    try {
      const head = await new Promise((resolve, reject) => {
        const parts = [];
        bucket
          .openDownloadStream(photoId, { start: 0, end: 256 })
          .on("data", (chunk) => parts.push(chunk))
          .on("error", reject)
          .on("end", () => resolve(Buffer.concat(parts)));
      });
      contentType = detectImage(head) || contentType;
    } catch (headError) {
      console.error("Error sniffing photo header:", headError);
    }
    res.set("Content-Type", contentType);

    // Create download stream
    const downloadStream = bucket.openDownloadStream(photoId);
    // Pipe errors surface asynchronously, outside the try/catch: a delete
    // or DB drop mid-stream must end the response, not throw unobserved.
    downloadStream.on("error", (streamError) => {
      console.error("Error streaming photo:", streamError);
      if (!res.headersSent) {
        res.status(500).json({ message: "Error streaming photo" });
      } else {
        res.destroy();
      }
    });

    // Pipe the file to response
    downloadStream.pipe(res);
  } catch (error) {
    res.status(500).json({
      message: "Error retrieving photo",
      error: error.message,
    });
  }
};

const getStudentInfo = async (req, res) => {
  const { rollNumber, studentId } = req.query;

  if (!rollNumber && !studentId) {
    return res.status(400).json({
      message: "Either RollNumber or StudentId must be provided",
    });
  }

  try {
    // Find student and populate class and batch
    let student;
    if (rollNumber) {
      student = await students.findOne({ rollNumber });
    } else if (studentId) {
      student = await students.findOne({
        _id: new mongoose.Types.ObjectId(studentId),
      });
    }
    if (!student) {
      return res.status(404).json({ message: "Student not found" });
    }

    // Get batch info
    const batchOfStudent = await Batches.findOne({ _id: student.batch });
    if (!batchOfStudent) {
      return res.status(404).json({ message: "Batch not found for student" });
    }
    const classOfStudent = await classes.findOne({ _id: student.class });
    if (!classOfStudent) {
      return res.status(404).json({ message: "Class not found for student" });
    }
    // Get total active days for the batch+class, using the same denominator
    // the checkout path uses when it computes the stored percentage.
    const totalDays = await activeDates.countDocuments({
      batch: student.batch,
      class: student.class,
      year: batchOfStudent.year,
    });

    // Get the latest 14 active dates for the batch
    const last14ActiveDays = await activeDates
      .find({
        batch: student.batch,
        class: student.class,
        year: batchOfStudent.year,
      })
      .sort({ date: -1 }) // Sort by date in descending order
      .limit(14) // Get only the latest 14 records
      .lean(); // Convert to plain JavaScript objects

    // Get student's attendance records
    const attendanceRecords = await records
      .find({
        student: student._id,
      })
      .lean();

    // Create attendance array with presence status for each active day
    const attendanceStatus = last14ActiveDays.map((activeDay) => {
      // Find if student has a record for this active day
      const record = attendanceRecords.find((record) =>
        moment(record.date).isSame(activeDay.date, "day"),
      );

      return !!record;
    });
    // Return the student info
    res.status(200).json({
      id: student.id,
      photo: student.photo,
      name: student.studentName,
      StudentClass: classOfStudent.className,
      batch: batchOfStudent.batch,
      rollNo: student.rollNumber,
      percentage: student.percentage,
      presentDays: student.noOfPresentDays,
      totalDays: totalDays,
      attendanceHistory: attendanceStatus,
    });
  } catch (error) {
    console.error("Error in getStudentInfo:", error);
    res.status(500).json({
      message: "Error fetching student info",
      error: error.message,
    });
  }
};

module.exports = {
  getStudents,
  addStudent,
  getStudentInfo,
  getStudentPhoto,
};
