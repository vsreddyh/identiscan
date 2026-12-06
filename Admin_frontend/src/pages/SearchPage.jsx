import { useState } from "react";
import axios from "axios";
import { useNavigate } from "react-router";
import { Search as SearchIcon, ScanFace } from "lucide-react";

const SearchPage = () => {
  const [search, setSearch] = useState("");
  const navigate = useNavigate();
  const [error, setError] = useState("");
  const Search = () => {
    axios
      .get(
        `${import.meta.env.VITE_SERVER}/admin/getStudentInfo/?rollNumber=${search}`,
      )
      .then((response) => {
        navigate(`/student/${response.data.id}`);
      })
      .catch((err) => {
        setError(err.response.data.message);
        console.log(err);
      });
  };
  return (
    <div className="min-h-screen flex flex-col bg-slate-100 font-sans text-slate-800">
      <header className="bg-slate-900 text-white">
        <div className="max-w-5xl mx-auto px-4 py-4 flex items-center justify-between">
          <div className="flex items-center gap-3">
            <span className="bg-indigo-500 rounded-xl p-2">
              <ScanFace size={22} className="text-white" />
            </span>
            <div>
              <div className="font-bold leading-tight">Identiscan</div>
              <div className="text-[11px] text-slate-400 leading-tight">
                Self-hosted face attendance
              </div>
            </div>
          </div>
          <button
            onClick={() => navigate("/login")}
            className="px-4 py-2 text-sm font-semibold bg-white/10 rounded-xl hover:bg-white/20 transition"
          >
            Staff login
          </button>
        </div>
      </header>

      <main className="flex-1 w-full max-w-5xl mx-auto px-4 py-10">
        <div className="bg-white rounded-2xl shadow-sm border border-slate-200 p-6 sm:p-10 text-center">
          <h1 className="text-2xl sm:text-3xl font-bold text-slate-900">
            Find your attendance record
          </h1>
          <p className="text-slate-500 mt-2 text-sm sm:text-base">
            Enter your roll number to view your profile, percentage, and
            14-day history.
          </p>
          <div className="w-full flex mt-6 max-w-2xl mx-auto">
            <div className="relative flex-grow">
              <SearchIcon
                size={18}
                className="absolute left-3 top-1/2 -translate-y-1/2 text-slate-400"
              />
              <input
                type="text"
                placeholder="e.g. 24CS001"
                value={search}
                onChange={(e) => setSearch(e.target.value)}
                onKeyDown={(e) => e.key === "Enter" && Search()}
                className="w-full pl-10 pr-4 py-3 border border-slate-300 rounded-l-xl focus:outline-none focus:ring-2 focus:ring-indigo-500 text-base"
              />
            </div>
            <button
              onClick={Search}
              className="px-6 py-3 bg-indigo-600 text-white font-semibold rounded-r-xl hover:bg-indigo-700 transition"
            >
              Search
            </button>
          </div>
          <p className="text-red-600 mt-3 text-sm min-h-5">{error}</p>
        </div>

      </main>

      <footer className="text-center text-xs text-slate-400 pb-6">
        Your photo never leaves campus — Identiscan runs on your school&apos;s
        own server.
      </footer>
    </div>
  );
};

export default SearchPage;
