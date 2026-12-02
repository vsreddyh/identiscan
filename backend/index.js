const express = require("express");
const mongoose = require("mongoose");
const cors = require("cors");
const bodyParser = require("body-parser");
const dotenv = require("dotenv");
const session = require("express-session");
const MongoDBStore = require("connect-mongodb-session")(session);
// Load environment variables
dotenv.config();
const fileUpload = require("express-fileupload");

const app = express();
const PORT = process.env.PORT || 5003;
const MONGODB_URI = process.env.MONGODB_URI || process.env.url;
// Middleware: cors() first so even early-rejected responses (e.g. the
// upload size limit below, which ends the response without calling next())
// carry CORS headers for the cross-origin frontends.
// Cap uploads: without limits the middleware buffers whole files in memory,
// so one large upload can exhaust the server. 10MB comfortably fits phone
// photos; over-limit uploads get a JSON 413 via limitHandler.
app.use(cors());
app.use(
  fileUpload({
    limits: { fileSize: 10 * 1024 * 1024 },
    abortOnLimit: true,
    limitHandler: (req, res) => {
      res
        .status(413)
        .json({ message: "File size limit exceeded (max 10MB)" });
    },
  }),
);
// MongoDB Connection
mongoose
  .connect(MONGODB_URI)
  .then(() => console.log("MongoDB connected successfully"))
  .catch((err) => console.error("MongoDB connection error:", err));

// MongoDB Session Store
const store = new MongoDBStore({
  uri: MONGODB_URI,
  collection: "sessions",
});

store.on("error", (error) => {
  console.error("Session store error:", error);
});

// Middleware
app.use(bodyParser.json()); // Parse JSON data
app.use(bodyParser.urlencoded({ extended: true })); // Parse form data

// Session Middleware
app.use(
  session({
    secret: process.env.SESSION_KEY,
    resave: false,
    saveUninitialized: false,
    store: store,
  }),
);

// Test Route
app.get("/", (req, res) => {
  res.send("Welcome to the Express Starter App!");
});

app.use("/admin", require("./route.js"));

// Start Server
app.listen(PORT, () => {
  console.log(`Server is running on http://localhost:${PORT}`);
});
