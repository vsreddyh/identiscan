import { useState, useEffect } from "react";
import axios from "axios";
import AdminLayout from "../components/AdminLayout";
import { BookOpen, Plus, Trash2, X } from "lucide-react";

const ManageClasses = () => {
  const [batches, setBatches] = useState([]);
  const [classes, setClasses] = useState([]);
  const [selectedBatch, setSelectedBatch] = useState(null);
  const [visibleCount, setVisibleCount] = useState(10);
  const [modalMode, setModalMode] = useState(null);
  const [selectedClass, setSelectedClass] = useState(null);
  const [newClassName, setNewClassName] = useState("");

  const getBatch = () => {
    axios
      .get(`${import.meta.env.VITE_SERVER}/admin/getActiveBatch`)
      .then((response) => {
        setBatches(response.data);
        console.log(response.data);
      })
      .catch((err) => {
        console.log(err);
      });
  };

  useEffect(() => {
    getBatch();
  }, []);

  const getClasses = () => {
    axios
      .get(`${import.meta.env.VITE_SERVER}/admin/getClass/${selectedBatch.id}`)
      .then((response) => {
        setClasses(response.data);
        console.log(response.data);
      })
      .catch((err) => {
        console.log(err);
      });
  };
  useEffect(() => {
    if (selectedBatch) {
      getClasses();
    }
  }, [selectedBatch]);

  const handleAddClass = () => {
    if (!newClassName || !selectedBatch) {
      alert("Please fill in all fields and select a batch.");
      return;
    }

    const newClass = {
      className: newClassName,
      batchId: selectedBatch.id,
    };

    axios
      .post(`${import.meta.env.VITE_SERVER}/admin/addClass`, newClass)
      .then((response) => {
        setClasses(response.data);
      })
      .catch((err) => {
        console.log(err);
      });
    setModalMode(null);
    setNewClassName("");
  };

  const handleDeleteClass = () => {
    axios
      .post(
        `${import.meta.env.VITE_SERVER}/admin/deleteClass/${selectedClass.id}`,
      )
      .then((response) => {
        setClasses(response.data);
      })
      .catch((err) => {
        console.log(err);
      });
    setModalMode(null);
    setSelectedClass(null);
  };

  const renderModal = () => {
    if (!modalMode) return null;

    const modalConfig = {
      add: {
        title: "Add New Class",
        submitText: "Create Class",
        onSubmit: handleAddClass,
      },
      delete: {
        title: "Confirm Deletion",
        submitText: "Delete",
        onSubmit: handleDeleteClass,
      },
    };

    const currentConfig = modalConfig[modalMode];

    return (
      <div className="fixed inset-0 z-50 flex items-center justify-center bg-black/50 backdrop-blur-sm">
        <div className="bg-white rounded-2xl shadow-2xl w-full max-w-md p-6 space-y-6">
          <div className="flex justify-between items-center">
            <h2 className="text-2xl font-bold text-gray-800">
              {currentConfig.title}
            </h2>
            <button
              onClick={() => setModalMode(null)}
              className="text-gray-500 hover:text-gray-700 transition"
            >
              <X size={22} />
            </button>
          </div>

          {modalMode === "add" && (
            <div>
              <div className="mt-4">
                <label className="block text-sm font-medium text-gray-700">
                  Class Name
                </label>
                <input
                  type="text"
                  value={newClassName}
                  onChange={(e) => setNewClassName(e.target.value)}
                  className="mt-1 block w-full rounded-md border-gray-300 shadow-sm focus:border-indigo-300 focus:ring focus:ring-indigo-200 focus:ring-opacity-50"
                  placeholder="Enter class name"
                />
              </div>
            </div>
          )}

          {modalMode === "delete" && (
            <p className="text-gray-600">
              Are you sure you want to delete &quot;{selectedClass.name}&quot; from{" "}
              {selectedBatch.name}?
              <br />
              This action cannot be undone.
            </p>
          )}

          <div className="flex justify-end space-x-3">
            <button
              onClick={() => setModalMode(null)}
              className="px-4 py-2 bg-gray-100 text-gray-800 rounded-lg hover:bg-gray-200 transition"
            >
              Cancel
            </button>
            <button
              onClick={currentConfig.onSubmit}
              className={`px-4 py-2 rounded-lg transition ${
                modalMode === "delete"
                  ? "bg-red-500 text-white hover:bg-red-600"
                  : "bg-indigo-500 text-white hover:bg-indigo-600"
              }`}
            >
              {currentConfig.submitText}
            </button>
          </div>
        </div>
      </div>
    );
  };

  return (
    <AdminLayout
      active="classes"
      title="Classes"
      subtitle="Sections inside a batch. Attendance days are activated per batch + class."
    >
      <div className="bg-white rounded-2xl shadow-sm border border-slate-200 overflow-hidden">
        <div className="p-4 sm:p-6">
          <div className="mb-6 flex flex-wrap gap-3 items-end">
            <div className="flex-grow min-w-48">
              <label className="block text-sm font-medium text-gray-700 mb-1">
                Select Batch
              </label>
              <select
                value={selectedBatch ? selectedBatch.id : ""}
                onChange={(e) => {
                  const batch = batches.find((b) => b.id == e.target.value);
                  setSelectedBatch(batch);
                  setVisibleCount(10);
                }}
                className="w-full px-4 py-2 border border-slate-300 rounded-xl focus:outline-none focus:ring-2 focus:ring-indigo-500 text-sm"
              >
                <option value="">Select a Batch</option>
                {batches.length === 0 ? (
                  <option value="" disabled>
                    No batches found
                  </option>
                ) : (
                  batches.map((batch) => (
                    <option key={batch.id} value={batch.id}>
                      {batch.name}
                    </option>
                  ))
                )}
              </select>
            </div>
            {selectedBatch && (
              <button
                onClick={() => setModalMode("add")}
                className="flex items-center space-x-2 bg-indigo-600 text-white px-4 py-2 rounded-xl hover:bg-indigo-700 transition text-sm font-semibold shadow-md shadow-indigo-600/20"
              >
                <Plus size={18} />
                <span>Add Class</span>
              </button>
            )}
          </div>

          {selectedBatch ? (
            classes.length > 0 ? (
              <div className="bg-white rounded-xl border border-slate-200">
                {classes.slice(0, visibleCount).map((cls) => (
                  <div
                    key={cls.id}
                    className="flex items-center justify-between px-6 py-4 border-b border-slate-100 last:border-b-0 hover:bg-slate-50 transition"
                  >
                    <div className="flex items-center space-x-4">
                      <BookOpen size={36} className="text-indigo-500" />

                      <div className="font-semibold text-gray-800">
                        {cls.name}
                      </div>
                    </div>
                    <div className="flex space-x-3">
                      <button
                        onClick={() => {
                          setSelectedClass(cls);
                          setModalMode("delete");
                        }}
                        className="text-red-500 hover:text-red-600 transition"
                        title="Delete"
                      >
                        <Trash2 size={20} />
                      </button>
                    </div>
                  </div>
                ))}
              </div>
            ) : (
              <div className="text-center text-gray-500 py-10 text-sm">
                No classes found for the selected batch
              </div>
            )
          ) : (
            <div className="text-center text-gray-500 py-10 text-sm">
              Please select a batch to view classes
            </div>
          )}

          {selectedBatch && visibleCount < classes.length && (
            <div className="text-center mt-6">
              <button
                onClick={() => setVisibleCount((prev) => prev + 10)}
                className="px-6 py-3 bg-indigo-600 text-white rounded-xl hover:bg-indigo-700 transition text-sm font-semibold"
              >
                Load More
              </button>
            </div>
          )}
        </div>
      </div>

      {renderModal()}
    </AdminLayout>
  );
};

export default ManageClasses;
