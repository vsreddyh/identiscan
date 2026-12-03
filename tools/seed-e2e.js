// Seed script for full-stack E2E measurement (uses the backend's own modules).
// Requires backend deps: (cd backend && npm install)
// Requires a running MongoDB; easiest is a scratch memory server (no repo changes):
//   mkdir -p /tmp/mongo-mem && npm init -y --prefix /tmp/mongo-mem >/dev/null
//   npm install --prefix /tmp/mongo-mem mongodb-memory-server mongoose
//   NODE_PATH=/tmp/mongo-mem/node_modules node -e "const{MongoMemoryServer}=require('mongodb-memory-server');MongoMemoryServer.create().then(m=>{console.log(m.getUri());setInterval(()=>{},1<<30);});"
// Usage: MONGODB_URI=<uri> node tools/seed-e2e.js <photo.jpg>
// Creates batch 2026 / class A / student TEST01 with GridFS photo + today's activeDate.
const fs = require("fs");
const path = require("path");
const ROOT = path.resolve(__dirname, "..");
const mongoose = require(path.join(ROOT, "backend/node_modules/mongoose"));
const Schema = require(path.join(ROOT, "backend/Schema.js"));
const { startOfSchoolDay } = require(path.join(ROOT, "backend/schoolTime.js"));

(async () => {
  const uri = process.env.MONGODB_URI;
  const photoPath = process.argv[2];
  if (!uri || !photoPath) throw new Error("need MONGODB_URI and photo path");
  await mongoose.connect(uri);
  const { Batches, classes, students, activeDates, getPhotosBucket } = Schema;

  await Promise.all([
    Batches.deleteMany({}), classes.deleteMany({}), students.deleteMany({}),
    activeDates.deleteMany({}), mongoose.model("records").deleteMany({}),
  ]);

  const batch = await Batches.create({ batch: "2026", year: 2026, status: true });
  const cls = await classes.create({ className: "A", batch: batch._id });

  const bucket = getPhotosBucket();
  const photoId = await new Promise((resolve, reject) => {
    const stream = bucket.openUploadStream("enroll.jpg", { contentType: "image/jpeg" });
    fs.createReadStream(photoPath).pipe(stream)
      .on("finish", () => resolve(stream.id)).on("error", reject);
  });

  const student = await students.create({
    studentName: "Perf Test", rollNumber: "TEST01",
    class: cls._id, batch: batch._id,
    percentage: 0, noOfPresentDays: 0, photo: photoId,
  });
  await activeDates.create({ date: startOfSchoolDay(), batch: batch._id, year: 2026, class: cls._id });
  console.log(JSON.stringify({ student: String(student._id), photo: String(photoId) }));
  await mongoose.disconnect();
})().catch((e) => { console.error("SEED_FAIL", e.message); process.exit(1); });
