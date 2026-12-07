import { useState } from "react";
import axios from "axios";
import { useNavigate } from "react-router";
import { ScanFace } from "lucide-react";

const Login = () => {
  const navigate = useNavigate();
  const [username, setUsername] = useState("");
  const [password, setPassword] = useState("");
  const [message, setMessage] = useState(null);
  const validatePassword = (e) => {
    const password = e.target.value;
    const regex =
      /^(?=.*[a-z])(?=.*[A-Z])(?=.*\d)(?=.*[!@#$%^&*(),.?":{}|<>])[A-Za-z\d!@#$%^&*(),.?":{}|<>]{8,}$/;
    if (!regex.test(password)) {
      e.target.setCustomValidity(
        "Password must contain uppercase, lowercase, number, and symbol.",
      );
    } else {
      e.target.setCustomValidity("");
    }
  };
  const handleUsernameChange = (e) => {
    setUsername(e.target.value);
  };
  const handlePassChange = (e) => {
    setPassword(e.target.value);
  };
  const handleSubmit = async (e) => {
    e.preventDefault();
    const data = {
      username: username,
      password: password,
    };
    axios
      .post(`${import.meta.env.VITE_SERVER}/admin/login`, data)
      .then((response) => {
        console.log(response);
        if (response.data.admin.master) {
          navigate("/manageAdmin");
        } else {
          navigate("/dashboard");
        }
      })
      .catch((error) => {
        setMessage(error.response.data);
      });
  };
  return (
    <div className="min-h-screen flex flex-col items-center justify-center p-4 bg-slate-100 font-sans">
      <div className="w-full max-w-sm bg-white rounded-2xl shadow-sm border border-slate-200 p-8">
        <div className="flex flex-col items-center mb-6">
          <span className="bg-indigo-500 rounded-2xl p-3 mb-3">
            <ScanFace size={28} className="text-white" />
          </span>
          <h1 className="text-2xl font-bold text-slate-900">Staff login</h1>
          <p className="text-sm text-slate-500 mt-1">
            Identiscan administration
          </p>
        </div>
        <form className="w-full flex flex-col gap-4">
          <input
            type="text"
            placeholder="Username"
            onChange={handleUsernameChange}
            value={username}
            className="p-2.5 border border-slate-300 rounded-xl focus:outline-none focus:ring-2 focus:ring-indigo-500 text-sm"
            required
          />
          <input
            type="password"
            placeholder="Password"
            onChange={handlePassChange}
            value={password}
            className="p-2.5 border border-slate-300 rounded-xl focus:outline-none focus:ring-2 focus:ring-indigo-500 text-sm"
            onInput={validatePassword}
            required
          />
          <button
            type="submit"
            onClick={handleSubmit}
            className="px-4 py-2.5 bg-indigo-600 text-white font-semibold rounded-xl hover:bg-indigo-700 transition"
          >
            Sign in
          </button>
        </form>
        <p className="text-red-500 text-sm mt-3 min-h-5">{message}</p>
      </div>
    </div>
  );
};

export default Login;
