# Identiscan — Face-Recognition Attendance System

Self-hostable attendance system: students check in with a roll number + live photo,
the backend matches it against the enrolled photo with `face_recognition` (dlib),
and records check-in/out with a 6-hour minimum-stay rule. Admins manage
batches/classes/students and view attendance percentages.

## Architecture (3 services + MongoDB)

| Service | Code | Default port |
|---|---|---|
| Express API | `backend/` | `5003` (`PORT`) |
| Flask face service | `flaskapp/face_recog_api.py` | `5004` |
| Attendance frontend (React 19 + Vite) | `Attendance_frontend/` | `VITE_SERVER` → backend URL |
| Admin frontend (React 19 + Vite) | `Admin_frontend/` | same backend |
| Linux touchscreen app (Electron) | `my-electron-app/` | wraps Attendance frontend |

Flow: Attendance frontend → `GET /admin/checkRoll` (roll number) → backend
verifies that an active date exists for the student's batch/class today →
`POST /admin/compare` (roll + live photo) → backend pulls the enrolled photo
from MongoDB GridFS (`photos` bucket) → forwards both images to Flask (`:5004`),
which returns a dlib 128-d embedding distance (match threshold 0.6) → backend
writes the `records` doc.

Rule (`backend/controllers/mark.js`):

- Before 12:00 the scan marks check-in. A second scan before noon is rejected
  as "already checked in".
- After 12:00 the scan is treated as check-out. It requires a morning check-in
  and a ≥ 6-hour gap; a first scan after noon has no morning check-in, so it is
  rejected. There is no late check-in path.

## Prerequisites

- Node 20.19+ (22.12+ recommended), Python 3.12+, MongoDB (local or Atlas)
- Python face stack: `pip install -r flaskapp/requirements.txt`
  (`face-recognition`, dlib — needs CMake + a C++ compiler to build)

## Setup

```bash
# 1. Face service
cd flaskapp && pip install -r requirements.txt && python face_recog_api.py  # :5004

# 2. API (needs MongoDB + SESSION_KEY)
cd backend && npm install
PORT=5003 SESSION_KEY=<random> MONGODB_URI=<uri> node index.js               # :5003

# 3. Frontends (point at the API)
cd Attendance_frontend && VITE_SERVER=http://localhost:5003 npm run dev
cd Admin_frontend && VITE_SERVER=http://localhost:5003 npm run dev
```

Notes:

- `MONGODB_URI` is the supported name; the older `url` variable is still read as
  a fallback.
- Inter-service URLs default to localhost. Set `FACE_API_URL` (default
  `http://localhost:5004`) for non-local deploys.
- The 12:00 check-in/out rule and day boundaries run on the school wall
  clock, not server-local time. Set `SCHOOL_TZ` (default `Asia/Kolkata`) if
  the school is in another timezone; all readers and writers share it.
- `SCHOOL_TZ` is read once at backend startup: **restart the backend**
  after changing it. An invalid value logs an error and falls back to UTC
  (check-ins keep working; fix the value and restart).
- **Upgrade with nothing in flight.** Dates stored before the school-clock
  change use server-local midnight and will not match the new lookups:
  after upgrading, re-run `POST /admin/activateToday`, otherwise
  `checkRoll`/`compare` answer 404 `No active date found`. Any check-in
  recorded that morning is stranded — its record misses the new lookup,
  so check-out answers 400 `No check-in record found`. Upgrade (and change
  timezones) before the school day starts, then re-activate.
- Auth: passwords are hashed with bcrypt and `express-session` is configured
  with a MongoDB store, but **no route enforces the session yet**. Every
  admin/batch/class/student/compare route is public, `cors()` is not configured
  for credentials, and the frontends do not send cookies. In particular
  `POST /admin/createAdmin` and `POST /admin/deleteAdmin/:id` are public. Add
  guards before exposing the API beyond a trusted network.
- Check-in requires an active date for the student's batch + class on the
  current day, created with `POST /admin/activateToday` (the admin dashboard has
  a button for this). Without one, `checkRoll` and `compare` return 404.
- Deleting a batch cascades to its classes, students, records, active dates, and
  the students' GridFS photos; deleting a class cascades to its students,
  records, active dates, and photos (Mongoose `pre("deleteOne")` hooks in
  `backend/Schema.js`). There is no endpoint to delete an individual student.
- Photo uploads are capped at 10MB (larger files get a JSON 413) and
  must be JPEG, PNG, GIF, or WebP by content sniffing, at least 100 bytes
  (`backend/validateImage.js`). Enrolled photos stored before this check
  are re-validated on read: invalid bytes are rejected at `compare` time
  and served as downloads, never as images.

## Face model

Matching uses dlib's ResNet embedding via the `face_recognition` package
(99.38% on LFW, per the model publisher — no in-repo evaluation).
First detected face only, Euclidean distance threshold 0.6
(`flaskapp/face_recog_api.py:35-40`).

## Client UI screenshots

| Client | Screenshot |
|---|---|
| Slint (dark theme) | ![Slint client — dark theme](docs/screenshots/slint.png) |
| Rune (CS101 active) | ![Rune client — CS101 active](docs/screenshots/rune.png) |
| Tauri (light) | ![Tauri client — light theme](docs/screenshots/tauri.png) |
| Electron (Chromium) | ![Electron client — Chromium](docs/screenshots/electron.png) |
