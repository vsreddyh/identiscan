import { useState, useEffect } from "react";
import AddStudentModal from "../components/AddStudentModal";
import AdminLayout from "../components/AdminLayout";
import axios from "axios";
import { useNavigate } from "react-router";
import { Plus, Users, TrendingUp, AlertTriangle, BadgeCheck } from "lucide-react";

const Dashboard = () => {
  const navigate = useNavigate();
  const [rows, setRows] = useState([]);
  const [nextRowStart, setNextRowStart] = useState(10);
  const [isModalOpen, setIsModalOpen] = useState(false);
  const [searchInput, setSearchInput] = useState("");
  const [stats, setStats] = useState({
    total: 0,
    truncated: false,
    average: 0,
    needAttention: 0,
    excellent: 0,
  });

  // State for dropdowns
  const [batches1, setBatches1] = useState([]);
  const [batches2, setBatches2] = useState([]);
  const [classes1, setClasses1] = useState([]);
  const [classes2, setClasses2] = useState([]);
  const [selectedBatch1, setSelectedBatch1] = useState(null);
  const [selectedBatch2, setSelectedBatch2] = useState(null);
  const [selectedClass1, setSelectedClass1] = useState(null);
  const [selectedClass2, setSelectedClass2] = useState(null);

  // Fetch students based on filters
  const fetchStudents = async () => {
    try {
      const params = {
        count: nextRowStart,
        ...(selectedBatch2 && { batch_id: selectedBatch2.id }),
        ...(selectedClass2 && { class_id: selectedClass2.id }),
        ...(searchInput && { search: searchInput }),
      };

      const response = await axios.get(
        `${import.meta.env.VITE_SERVER}/admin/getStudents`,
        { params },
      );

      const formattedRows = response.data.map((student) => ({
        id: student.student_id,
        name: student.studentName,
        roll: student.rollNumber,
        percentage: student.percentage,
      }));

      setRows(formattedRows);
    } catch (error) {
      console.error("Error fetching students:", error);
      setRows([]);
    }
  };

  // Overview stats (single wide fetch, no backend change). getStudents
  // answers a limit, not a total: probe one past the display limit so an
  // exact-1000 deployment is not mislabeled, and stats follow the same
  // batch/class filters as the rows below.
  const STAT_LIMIT = 1000;
  const fetchStats = async () => {
    try {
      const response = await axios.get(
        `${import.meta.env.VITE_SERVER}/admin/getStudents`,
        {
          params: {
            count: STAT_LIMIT + 1,
            ...(selectedBatch2 && { batch_id: selectedBatch2.id }),
            ...(selectedClass2 && { class_id: selectedClass2.id }),
          },
        },
      );
      const page = response.data || [];
      const truncated = page.length > STAT_LIMIT;
      const list = truncated ? page.slice(0, STAT_LIMIT) : page;
      const total = list.length;
      const average =
        total === 0
          ? 0
          : Math.round(
              (list.reduce((sum, s) => sum + (s.percentage || 0), 0) / total) *
                10,
            ) / 10;
      setStats({
        total,
        truncated,
        average,
        needAttention: list.filter((s) => (s.percentage || 0) < 75).length,
        excellent: list.filter((s) => (s.percentage || 0) >= 90).length,
      });
    } catch (error) {
      console.error("Error fetching stats:", error);
      // Any failure (404 empty scope, 500, network): reset, matching the
      // rows behaviour (setRows([])), so cards never show another scope's
      // numbers as current.
      setStats({ total: 0, truncated: false, average: 0, needAttention: 0, excellent: 0 });
    }
  };

  // Stats follow the batch/class filters, like the rows do.
  useEffect(() => {
    fetchStats();
    // eslint-disable-next-line react-hooks/exhaustive-deps
  }, [selectedBatch2, selectedClass2]);

  // Fetch students whenever filters change
  useEffect(() => {
    fetchStudents();
  }, [selectedBatch2, selectedClass2, searchInput, nextRowStart]);

  // Fetch batches
  useEffect(() => {
    axios
      .get(`${import.meta.env.VITE_SERVER}/admin/getActiveBatch`)
      .then((response) => {
        setBatches1(response.data);
        setBatches2(response.data);
      })
      .catch((error) => console.error("Error fetching batches:", error));
  }, []);

  // Fetch classes for first batch
  useEffect(() => {
    if (selectedBatch1) {
      axios
        .get(
          `${import.meta.env.VITE_SERVER}/admin/getClass/${selectedBatch1.id}`,
        )
        .then((response) => setClasses1(response.data))
        .catch((error) =>
          console.error("Error fetching classes for batch 1:", error),
        );
    } else {
      setClasses1([]);
    }
  }, [selectedBatch1]);

  // Fetch classes for second batch
  useEffect(() => {
    if (selectedBatch2) {
      axios
        .get(
          `${import.meta.env.VITE_SERVER}/admin/getClass/${selectedBatch2.id}`,
        )
        .then((response) => setClasses2(response.data))
        .catch((error) =>
          console.error("Error fetching classes for batch 2:", error),
        );
    } else {
      setClasses2([]);
    }
  }, [selectedBatch2]);

  const addDay = () => {
    const body = {
      classId: null,
      batchId: null,
    };
    if (selectedBatch1 != null) {
      body.batchId = selectedBatch1.id;
    }
    if (selectedClass1 != null) {
      body.classId = selectedClass1.id;
    }
    axios
      .post(`${import.meta.env.VITE_SERVER}/admin/activateToday`, body)
      .then(() => {
        alert("Added today");
        // Show what was just activated: mirror the activate scope into the
        // view filters. The filter effects refetch with the mirrored scope;
        // only fetch directly when the scopes were already equal (no effect
        // fires then). Never both: the direct calls close over the old
        // scope and could clobber the effect-driven results if they land last.
        const sameScope =
          (selectedBatch2?.id ?? null) === (selectedBatch1?.id ?? null) &&
          (selectedClass2?.id ?? null) === (selectedClass1?.id ?? null);
        setSelectedBatch2(selectedBatch1);
        setSelectedClass2(selectedClass1);
        if (sameScope) {
          fetchStudents();
          fetchStats();
        }
      })
      .catch((error) =>
        console.error("Error activating day for class 1:", error),
      );
  };

  const handleShowMore = () => {
    setNextRowStart((prevCount) => prevCount + 10);
  };

  const handleAddStudent = () => {
    // Refresh the student list after adding a new student
    fetchStudents();
    fetchStats();
  };

  const statCards = [
    {
      label: "Total students",
      value: stats.truncated ? `${stats.total}+` : stats.total,
      Icon: Users,
      ring: "bg-indigo-50 text-indigo-600",
    },
    {
      label: "Average attendance",
      value: `${stats.average}%`,
      Icon: TrendingUp,
      ring: "bg-emerald-50 text-emerald-600",
    },
    {
      label: "Need attention (<75%)",
      value: stats.truncated ? `${stats.needAttention}+` : stats.needAttention,
      Icon: AlertTriangle,
      ring: "bg-red-50 text-red-600",
    },
    {
      label: "Excellent (90%+)",
      value: stats.truncated ? `${stats.excellent}+` : stats.excellent,
      Icon: BadgeCheck,
      ring: "bg-amber-50 text-amber-600",
    },
  ];

  return (
    <AdminLayout
      active="dashboard"
      title="Overview"
      subtitle="Attendance at a glance — activate today, then watch check-ins roll in."
      actions={
        <button
          onClick={addDay}
          className="bg-indigo-600 text-white py-2 px-5 rounded-xl shadow-md shadow-indigo-600/20 hover:bg-indigo-700 transition text-sm font-semibold"
        >
          Activate today
        </button>
      }
    >
      {/* Stat cards */}
      <div className="grid grid-cols-2 xl:grid-cols-4 gap-4 mb-6">
        {statCards.map(({ label, value, Icon, ring }) => (
          <div
            key={label}
            className="bg-white rounded-2xl shadow-sm border border-slate-200 p-4 flex items-center gap-3"
          >
            <span className={`rounded-xl p-2.5 ${ring}`}>
              <Icon size={22} />
            </span>
            <div>
              <div className="text-2xl font-bold text-slate-900 leading-none">
                {value}
              </div>
              <div className="text-xs text-slate-500 mt-1">{label}</div>
            </div>
          </div>
        ))}
      </div>
      {stats.truncated && (
        <p className="text-xs text-slate-500 -mt-3 mb-6">
          Based on the first {STAT_LIMIT} students for the current
          batch/class filters — narrow the filters for exact totals.
        </p>
      )}

      {/* Activate-day scope */}
      <div className="bg-white rounded-2xl shadow-sm border border-slate-200 p-4 mb-4">
        <div className="text-xs font-semibold uppercase tracking-wide text-slate-500 mb-3">
          Activate attendance day for
        </div>
        <div className="flex flex-wrap gap-3">
          <select
            value={selectedBatch1?.id || ""}
            onChange={(e) => {
              setSelectedBatch1(batches1.find((b) => b.id == e.target.value));
              // Mismatched class would 404 as empty: clear it with the batch.
              setSelectedClass1(null);
            }}
            className="p-2 rounded-xl border border-slate-300 shadow-sm focus:ring-2 focus:ring-indigo-500 text-sm"
          >
            <option value="">All Batches</option>
            {batches1.length > 0 ? (
              batches1.map((batch) => (
                <option key={batch.id} value={batch.id}>
                  {batch.name}
                </option>
              ))
            ) : (
              <option>No Batches Available</option>
            )}
          </select>
          <select
            value={selectedClass1?.id || ""}
            onChange={(e) =>
              setSelectedClass1(classes1.find((c) => c.id == e.target.value))
            }
            disabled={!selectedBatch1}
            className="p-2 rounded-xl border border-slate-300 shadow-sm focus:ring-2 focus:ring-indigo-500 text-sm disabled:opacity-60"
          >
            <option value="">All Classes</option>
            {classes1.length > 0 ? (
              classes1.map((cls) => (
                <option key={cls.id} value={cls.id}>
                  {cls.name}
                </option>
              ))
            ) : (
              <option>
                {selectedBatch1
                  ? "No Classes Available"
                  : "Select a Batch First"}
              </option>
            )}
          </select>
        </div>
      </div>

      {/* Filters + rows */}
      <div className="bg-white rounded-2xl shadow-sm border border-slate-200 overflow-hidden">
        <div className="p-4 border-b border-slate-100 flex flex-wrap gap-3">
          <select
            value={selectedBatch2?.id || ""}
            onChange={(e) => {
              setSelectedBatch2(batches2.find((b) => b.id == e.target.value));
              // Mismatched class would 404 as empty: clear it with the batch.
              setSelectedClass2(null);
            }}
            className="p-2 rounded-xl border border-slate-300 shadow-sm focus:ring-2 focus:ring-indigo-500 text-sm"
          >
            <option value="">All Batches</option>
            {batches2.length > 0 ? (
              batches2.map((batch) => (
                <option key={batch.id} value={batch.id}>
                  {batch.name}
                </option>
              ))
            ) : (
              <option>No Batches Available</option>
            )}
          </select>
          <select
            value={selectedClass2?.id || ""}
            onChange={(e) =>
              setSelectedClass2(classes2.find((c) => c.id == e.target.value))
            }
            disabled={!selectedBatch2}
            className="p-2 rounded-xl border border-slate-300 shadow-sm focus:ring-2 focus:ring-indigo-500 text-sm disabled:opacity-60"
          >
            <option value="">All Classes</option>
            {classes2.length > 0 ? (
              classes2.map((cls) => (
                <option key={cls.id} value={cls.id}>
                  {cls.name}
                </option>
              ))
            ) : (
              <option>
                {selectedBatch2
                  ? "No Classes Available"
                  : "Select a Batch First"}
              </option>
            )}
          </select>
          <input
            type="text"
            placeholder="Search name or roll…"
            value={searchInput}
            onChange={(e) => setSearchInput(e.target.value)}
            className="p-2 flex-1 min-w-40 rounded-xl border border-slate-300 shadow-sm focus:ring-2 focus:ring-indigo-500 text-sm"
          />
          <button
            onClick={() => setIsModalOpen(true)}
            className="bg-emerald-500 text-white py-2 px-4 rounded-xl shadow-md shadow-emerald-500/20 hover:bg-emerald-600 transition flex items-center gap-2 text-sm font-semibold"
          >
            <Plus size={18} />
            Add Student
          </button>
        </div>

        <div className="hidden sm:grid grid-cols-[1fr_11rem_140px_150px] gap-2 px-6 py-2 text-xs font-semibold uppercase tracking-wide text-slate-400 bg-slate-50">
          <span>Student</span>
          <span>Roll number</span>
          <span>Attendance</span>
          <span className="text-right">Profile</span>
        </div>
        {rows.length > 0 ? (
          rows.map((row) => {
            const low = (row.percentage || 0) < 75;
            return (
              <div
                key={row.id}
                className={`flex flex-wrap items-center gap-x-6 gap-y-2 px-6 py-3.5 border-t border-slate-100 hover:bg-slate-50 transition ${
                  low ? "bg-red-50/40" : ""
                }`}
              >
                <span className="min-w-44 flex-1">
                  <span className="block font-medium text-slate-800">
                    {row.name}
                  </span>
                  <span className="block text-slate-500 text-sm sm:hidden">
                    {row.roll}
                  </span>
                </span>
                <span className="hidden sm:block w-44 text-slate-500 text-sm">
                  {row.roll}
                </span>
                <span
                  className={`inline-flex w-fit items-center px-2.5 py-1 rounded-full text-xs font-bold ${
                    low
                      ? "bg-red-100 text-red-700"
                      : "bg-emerald-100 text-emerald-700"
                  }`}
                >
                  {row.percentage}%
                </span>
                <span className="ml-auto">
                  <button
                    onClick={() => navigate(`/student/${row.id}`)}
                    className="bg-indigo-600 text-white py-1.5 px-4 rounded-lg shadow-sm hover:bg-indigo-700 transition text-sm font-medium"
                  >
                    Show More
                  </button>
                </span>
              </div>
            );
          })
        ) : (
          <div className="p-10 text-center text-slate-500">
            No students found matching the criteria
          </div>
        )}
      </div>

      {/* Show More Button */}
      <div className="text-center mt-6">
        <button
          onClick={handleShowMore}
          className="bg-slate-700 text-white py-2 px-6 rounded-xl shadow-md hover:bg-slate-800 transition text-sm font-semibold"
        >
          Show More Students
        </button>
      </div>

      {/* Add Student Modal */}
      <AddStudentModal
        isOpen={isModalOpen}
        onClose={() => setIsModalOpen(false)}
        onAddStudent={handleAddStudent}
      />
    </AdminLayout>
  );
};

export default Dashboard;
