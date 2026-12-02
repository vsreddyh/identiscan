// Magic-byte image validation for uploaded photos.
//
// The multipart MIME type and filename come from the client and are trivially
// spoofed, so accept an upload only when its leading bytes match a known
// image format. No extra dependency: JPEG/PNG/WebP/GIF signatures only.
const SIGNATURES = [
  {
    mime: "image/jpeg",
    test: (b) => b.length >= 3 && b[0] === 0xff && b[1] === 0xd8 && b[2] === 0xff,
  },
  {
    mime: "image/png",
    test: (b) =>
      b.length >= 8 &&
      b[0] === 0x89 &&
      b[1] === 0x50 &&
      b[2] === 0x4e &&
      b[3] === 0x47 &&
      b[4] === 0x0d &&
      b[5] === 0x0a &&
      b[6] === 0x1a &&
      b[7] === 0x0a,
  },
  {
    mime: "image/gif",
    test: (b) =>
      b.length >= 6 &&
      b[0] === 0x47 &&
      b[1] === 0x49 &&
      b[2] === 0x46 &&
      b[3] === 0x38 &&
      (b[4] === 0x37 || b[4] === 0x39) &&
      b[5] === 0x61,
  },
  {
    mime: "image/webp",
    test: (b) =>
      b.length >= 12 &&
      b.toString("ascii", 0, 4) === "RIFF" &&
      b.toString("ascii", 8, 12) === "WEBP",
  },
];

// Returns the detected image MIME type, or null when the buffer is not a
// supported image. Never trusts the client-supplied MIME type or filename.
// Header-only sniffing cannot tell a truncated-but-valid header from a full
// image, so buffers under MIN_BYTES (100) are rejected: no real enrolment
// or kiosk photo is that small, and a 3-byte "JPEG" would only 500 later in
// Flask. Documented floor — tiny but magic-valid images are refused openly
// rather than failing obscurely downstream.
const MIN_BYTES = 100;

function detectImage(buffer) {
  if (!Buffer.isBuffer(buffer) || buffer.length < MIN_BYTES) {
    return null;
  }
  for (const { mime, test } of SIGNATURES) {
    try {
      if (test(buffer)) {
        return mime;
      }
    } catch {
      return null;
    }
  }
  return null;
}

module.exports = { detectImage };
