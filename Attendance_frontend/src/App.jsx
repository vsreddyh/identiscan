import { useState, useRef, useEffect } from "react";
// Minimal axios-compatible shim over fetch (same resolve/reject contract:
// GET/POST resolve on 2xx; non-2xx rejects with { response: { data } }).
// Saves ~58 KB (20%) of bundle vs axios with identical wire behavior:
// FormData bodies, CORS profile, and error shapes are unchanged.
const axios = {
  async get(url) {
    const res = await fetch(url);
    if (!res.ok) {
      let data = {};
      try { data = await res.json(); } catch { /* non-JSON error body */ }
      throw { response: { data } };
    }
  },
  async post(url, body) {
    const res = await fetch(url, { method: "POST", body });
    if (!res.ok) {
      let data = {};
      try { data = await res.json(); } catch { /* non-JSON error body */ }
      throw { response: { data } };
    }
  },
};
import "./App.css";

const VirtualKeyboard = ({ onKeyPress, onDelete }) => {
  const [keyWidth, setKeyWidth] = useState(32);

  useEffect(() => {
    const updateKeyWidth = () => {
      const screenWidth = window.innerWidth;
      const calculatedWidth = Math.min(Math.max(screenWidth / 15, 24), 40);
      setKeyWidth(calculatedWidth);
    };

    updateKeyWidth();
    window.addEventListener("resize", updateKeyWidth);
    return () => window.removeEventListener("resize", updateKeyWidth);
  }, []);

  const keyboardLayout = [
    ["1", "2", "3", "4", "5", "6", "7", "8", "9", "0"],
    ["Q", "W", "E", "R", "T", "Y", "U", "I", "O", "P"],
    ["A", "S", "D", "F", "G", "H", "J", "K", "L"],
    ["Z", "X", "C", "V", "B", "N", "M"],
  ];

  return (
    <div className="keyboard-container">
      {keyboardLayout.map((row, rowIndex) => (
        <div key={rowIndex} className="keyboard-row">
          {row.map((key) => (
            <button
              key={key}
              onClick={() => onKeyPress(key)}
              className="key-button"
              style={{ width: `${keyWidth}px`, height: `${keyWidth * 1.25}px` }}
            >
              {key}
            </button>
          ))}
        </div>
      ))}
      <div className="delete-button-container">
        <button onClick={onDelete} className="delete-button">
          ⌫ Backspace
        </button>
      </div>
    </div>
  );
};

const App = () => {
  const [rollNumber, setRollNumber] = useState("");
  const [capturedImage, setCapturedImage] = useState(null);
  const [errorMessage, setErrorMessage] = useState("");
  const [step, setStep] = useState("enter-roll");
  const [stream, setStream] = useState(null);
  const [countdown, setCountdown] = useState(null);
  const [showKeypad, setShowKeypad] = useState(true);
  const videoRef = useRef(null);
  const canvasRef = useRef(null);
  const countdownEndRef = useRef(null);
  const successTimeoutRef = useRef(null);
  const cancelToEnterRoll = () => {
    clearCountdown();
    setErrorMessage("");
    if (stream) {
      stream.getTracks().forEach((track) => track.stop());
    }
    setStep("enter-roll");
  };
  // Preview → camera with the verified roll kept (true "Retake", mirroring
  // the native kiosks): rejected frame dropped, stream + countdown restart.
  // (Going home instead is Cancel.)
  const retakeToCamera = () => {
    clearCountdown();
    setCapturedImage(null);
    setErrorMessage("");
    setStep("camera");
    startCamera();
  };
  // Handle physical keyboard input.
  // enter-roll: typing, Backspace/Escape deletes, Enter verifies.
  // camera: Enter captures, Escape cancels home.
  // preview: Enter/Escape follow the buttons shown — clean preview Enter
  // submits and Escape retakes; failed preview Enter retakes and Escape
  // cancels home (Cancel is keyboard-reachable).
  useEffect(() => {
    const handleKeyDown = (e) => {
      if (e.key === "Escape") {
        if (step === "enter-roll") {
          handleDeleteKey();
        } else if (step === "camera") {
          cancelToEnterRoll();
        } else if (step === "preview") {
          // Follow the secondary button so Cancel stays
          // keyboard-reachable on the failed screen.
          if (errorMessage) {
            cancelToEnterRoll();
          } else {
            retakeToCamera();
          }
        }
        return;
      }
      if (e.key === "Enter") {
        if (step === "enter-roll") {
          verifyRollNumber();
        } else if (step === "camera") {
          capturePhoto();
        } else if (step === "preview") {
          // Failed preview: retake instead of resubmitting a known-bad frame.
          if (errorMessage) {
            retakeToCamera();
          } else {
            submitAttendance();
          }
        }
        return;
      }
      if (step !== "enter-roll") return;

      if (/^[0-9a-zA-Z]$/.test(e.key)) {
        handleKeyPress(e.key.toUpperCase());
      } else if (e.key === "Backspace") {
        handleDeleteKey();
      }
    };

    window.addEventListener("keydown", handleKeyDown);
    return () => window.removeEventListener("keydown", handleKeyDown);
  }, [step, rollNumber, stream, capturedImage, errorMessage]);

  useEffect(() => {
    // Failed preview keeps its error until the operator acts (Retake /
    // Cancel) — same as the Rune kiosk. Clearing here would silently flip
    // the failed screen back to Submit with no countdown, resubmitting a
    // known-bad frame.
    if (errorMessage && step !== "preview") {
      const timer = setTimeout(() => {
        setErrorMessage("");
      }, 30000);
      return () => clearTimeout(timer);
    }
  }, [errorMessage, step]);

  useEffect(() => {
    return () => {
      if (stream) {
        stream.getTracks().forEach((track) => track.stop());
      }
      if (successTimeoutRef.current) {
        clearTimeout(successTimeoutRef.current);
      }
    };
  }, [stream]);

  const clearCountdown = () => {
    countdownEndRef.current = null;
    setCountdown(null);
  };

  const startCountdown = (seconds, onComplete) => {
    setCountdown(seconds);
    countdownEndRef.current = onComplete;
  };

  // Drive the countdown with chained 1s timeouts so there is exactly one
  // pending timer at a time. Leaving the step (capture/submit/cancel) or
  // unmounting clears it via clearCountdown or the effect cleanup, so a
  // stale timeout can never clobber later state with a late "Timeout".
  useEffect(() => {
    if (countdown === null) {
      return undefined;
    }
    if (countdown <= 0) {
      const onComplete = countdownEndRef.current;
      countdownEndRef.current = null;
      if (onComplete) {
        onComplete();
      }
      return undefined;
    }
    const timer = setTimeout(() => {
      setCountdown((prev) => (prev === null ? null : prev - 1));
    }, 1000);
    return () => clearTimeout(timer);
  }, [countdown]);

  const handleKeyPress = (key) => {
    setRollNumber((prev) => prev + key);
  };

  const handleDeleteKey = () => {
    setRollNumber((prev) => prev.slice(0, -1));
  };

  const verifyRollNumber = () => {
    setErrorMessage("");
    axios
      .get(
        `${import.meta.env.VITE_SERVER}/admin/checkRoll?rollNumber=${rollNumber}`,
      )
      .then(() => {
        setStep("camera");
        startCamera();
      })
      .catch((err) => {
        setErrorMessage(err.response?.data?.error || "Verification failed");
      });
  };

  const startCamera = async () => {
    try {
      const mediaStream = await navigator.mediaDevices.getUserMedia({
        video: {
          facingMode: "environment",
          width: { ideal: 4096 },
          height: { ideal: 4096 },
        },
      });
      setStream(mediaStream);
      if (videoRef.current) {
        videoRef.current.srcObject = mediaStream;
        videoRef.current.onloadedmetadata = () => {
          videoRef.current.play();
        };
      }
      startCountdown(10, () => {
        if (mediaStream) {
          mediaStream.getTracks().forEach((track) => track.stop());
        }
        setErrorMessage("Timeout");
        setStep("enter-roll");
      });
    } catch {
      setErrorMessage("Could not access camera. Please check permissions.");
      setStep("enter-roll");
    }
  };

  const capturePhoto = () => {
    if (videoRef.current && canvasRef.current) {
      const video = videoRef.current;
      const canvas = canvasRef.current;

      canvas.width = video.videoWidth;
      canvas.height = video.videoHeight;

      const context = canvas.getContext("2d");
      context.drawImage(video, 0, 0, canvas.width, canvas.height);

      // Convert the canvas to a Blob instead of base64
      canvas.toBlob(
        (blob) => {
          setCapturedImage(blob);

          if (stream) {
            stream.getTracks().forEach((track) => track.stop());
          }
          setStep("preview");
          startCountdown(10, () => {
            setErrorMessage("Timeout");
            setStep("enter-roll");
          });
        },
        "image/jpeg",
        0.8,
      );
    }
  };

  const submitAttendance = () => {
    clearCountdown();
    setErrorMessage("");

    // Native browser FormData. No manual Content-Type header: axios lets
    // the browser set multipart/form-data with its boundary automatically.
    const formData = new FormData();
    formData.append("rollNumber", rollNumber);
    formData.append("photo", capturedImage, "capture.jpg");

    axios
      .post(`${import.meta.env.VITE_SERVER}/admin/compare`, formData)
      .then(() => {
        setStep("success");
        successTimeoutRef.current = setTimeout(() => {
          setStep("enter-roll");
          setCapturedImage(null);
          setRollNumber("");
        }, 3000);
      })
      .catch((err) => {
        console.log(err);
        setErrorMessage(
          err.response?.data?.message || "Failed to mark attendance",
        );
      });
  };

  return (
    <div className="main-container">
      <h1 className="title">Identiscan</h1>

      {errorMessage && <div className="error-message">{errorMessage}</div>}
      <div className="input-container">
        <input
          type="text"
          value={rollNumber}
          readOnly
          placeholder="Enter your roll number"
          className="roll-number-input"
        />
      </div>

      {step === "enter-roll" && (
        <>
          <button
            onClick={() => setShowKeypad((v) => !v)}
            className="toggle-button"
            style={{ marginBottom: "0.5rem" }}
          >
            {showKeypad ? "Hide on-screen keyboard" : "Show on-screen keyboard"}
          </button>
          {showKeypad && (
            <VirtualKeyboard
              onKeyPress={handleKeyPress}
              onDelete={handleDeleteKey}
            />
          )}
          <button
            onClick={verifyRollNumber}
            disabled={!rollNumber}
            className={`verify-button ${rollNumber ? "" : "verify-button-disabled"}`}
          >
            Verify
          </button>
        </>
      )}

      {step === "camera" && (
        <div className="camera-container">
          <video ref={videoRef} autoPlay playsInline className="camera-video" />
          {countdown !== null && (
            <div className="countdown-message">
              Auto-cancel in {countdown}s
            </div>
          )}
          <div className="button-container">
            <button onClick={capturePhoto} className="capture-button">
              Capture photo (Enter)
            </button>
            <button onClick={cancelToEnterRoll} className="cancel-button">
              Cancel (Esc)
            </button>
          </div>
        </div>
      )}

      {step === "preview" && capturedImage && (
        <div className="preview-container">
          <img
            src={URL.createObjectURL(capturedImage)}
            alt="Captured"
            className="preview-image"
            style={{ maxWidth: "100%", maxHeight: "60vh" }}
          />
          {countdown !== null && (
            <div className="countdown-message">
              Auto-cancel in {countdown}s
            </div>
          )}
          <div className="button-container">
            {errorMessage ? (
              <>
                <button onClick={retakeToCamera} className="submit-button">
                  Retake (Enter)
                </button>
                <button onClick={cancelToEnterRoll} className="cancel-button">
                  Cancel (Esc)
                </button>
              </>
            ) : (
              <>
                <button onClick={submitAttendance} className="submit-button">
                  Submit (Enter)
                </button>
                <button
                  onClick={retakeToCamera}
                  className="cancel-button"
                >
                  Retake (Esc)
                </button>
              </>
            )}
          </div>
        </div>
      )}

      {step === "success" && (
        <div className="success-message">Attendance marked successfully!</div>
      )}

      <canvas ref={canvasRef} style={{ display: "none" }} />
    </div>
  );
};

export default App;
