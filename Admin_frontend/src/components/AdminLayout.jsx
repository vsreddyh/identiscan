import { useState } from "react";
import { useNavigate, useLocation } from "react-router";
import {
  LayoutDashboard,
  GraduationCap,
  BookOpen,
  ShieldCheck,
  LogOut,
  ScanFace,
} from "lucide-react";
import axios from "axios";

const NAV = [
  { key: "dashboard", label: "Overview", path: "/dashboard", Icon: LayoutDashboard },
  { key: "batches", label: "Batches", path: "/manageBatches", Icon: GraduationCap },
  { key: "classes", label: "Classes", path: "/manageClasses", Icon: BookOpen },
  { key: "admins", label: "Admins", path: "/manageAdmin", Icon: ShieldCheck },
];

const AdminLayout = ({ active, title, subtitle, actions, children }) => {
  const navigate = useNavigate();
  const location = useLocation();
  const current =
    active || NAV.find((n) => n.path === location.pathname)?.key || "dashboard";

  const [logoutFailed, setLogoutFailed] = useState(false);

  // Only leave on success: a failed logout must NOT look like one —
  // the server session may still be alive, so stay and say so.
  const logout = () => {
    setLogoutFailed(false);
    axios
      .post(`${import.meta.env.VITE_SERVER}/admin/logout`)
      .then(() => navigate("/"))
      .catch(() => setLogoutFailed(true));
  };

  return (
    <div className="min-h-screen bg-slate-100 font-sans text-slate-800 flex">
      {/* Sidebar */}
      <aside className="w-60 shrink-0 bg-slate-900 text-slate-200 hidden md:flex flex-col">
        <div className="flex items-center gap-3 px-5 h-16 border-b border-white/10">
          <span className="bg-indigo-500 rounded-xl p-2">
            <ScanFace size={22} className="text-white" />
          </span>
          <div>
            <div className="font-bold text-white leading-tight">Identiscan</div>
            <div className="text-[11px] text-slate-400 leading-tight">
              Self-hosted attendance
            </div>
          </div>
        </div>
        <nav className="flex-1 px-3 py-4 space-y-1">
          {NAV.map(({ key, label, path, Icon }) => (
            <button
              key={key}
              onClick={() => navigate(path)}
              className={`w-full flex items-center gap-3 px-3 py-2.5 rounded-xl text-sm font-medium transition ${
                current === key
                  ? "bg-indigo-500 text-white shadow-lg shadow-indigo-950/40"
                  : "text-slate-300 hover:bg-white/10 hover:text-white"
              }`}
            >
              <Icon size={18} />
              {label}
            </button>
          ))}
        </nav>
        <div className="p-3 border-t border-white/10">
          <button
            onClick={logout}
            className="w-full flex items-center gap-3 px-3 py-2.5 rounded-xl text-sm font-medium text-slate-300 hover:bg-red-500/20 hover:text-red-200 transition"
          >
            <LogOut size={18} />
            Logout
          </button>
          {logoutFailed && (
            <p className="text-xs text-red-300 mt-2 px-1">
              Logout failed — still signed in. Retry.
            </p>
          )}
        </div>
      </aside>

      {/* Main */}
      <div className="flex-1 min-w-0">
        {/* Mobile top bar */}
        <div className="md:hidden bg-slate-900 text-white px-4 py-3 flex items-center justify-between sticky top-0 z-40">
          <div className="flex items-center gap-2">
            <ScanFace size={20} />
            <span className="font-bold">Identiscan</span>
          </div>
          <div className="flex gap-1">
            {NAV.map(({ key, path, Icon }) => (
              <button
                key={key}
                onClick={() => navigate(path)}
                className={`p-2 rounded-lg ${current === key ? "bg-indigo-500" : "hover:bg-white/10"}`}
                aria-label={key}
              >
                <Icon size={18} />
              </button>
            ))}
            <button
              onClick={logout}
              className={`p-2 rounded-lg hover:bg-white/10 ${logoutFailed ? "text-red-300 ring-1 ring-red-400" : ""}`}
              aria-label="Logout"
              title="Logout"
            >
              <LogOut size={18} />
            </button>
          </div>
        </div>
        {logoutFailed && (
          <div className="md:hidden bg-red-100 border border-red-200 text-red-700 text-xs px-4 py-2">
            Logout failed — still signed in. Retry.
          </div>
        )}

        <main className="p-4 sm:p-6 lg:p-8 max-w-6xl mx-auto w-full">
          {(title || actions) && (
            <div className="flex flex-wrap items-end justify-between gap-3 mb-6">
              <div>
                {title && (
                  <h1 className="text-2xl font-bold text-slate-900">{title}</h1>
                )}
                {subtitle && (
                  <p className="text-sm text-slate-500 mt-1">{subtitle}</p>
                )}
              </div>
              {actions && <div className="flex gap-2">{actions}</div>}
            </div>
          )}
          {children}
        </main>
      </div>
    </div>
  );
};

export default AdminLayout;
