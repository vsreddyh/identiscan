// School-wall-clock helpers for attendance day boundaries.
//
// The 12:00 check-in/check-out rule and the active-date matching must follow
// the school's timezone, not the server's: a server on UTC serving an IST
// school would otherwise shift "noon" by hours. All day-boundary reads and
// writes (activateToday, checkRoll, compare) go through startOfSchoolDay()
// so stored `date` values stay mutually comparable.
//
// Uses only the built-in Intl API (no extra dependency). IST has no DST, so
// the single-pass offset below is exact; for offset-changing zones it is
// accurate except around a midnight transition, which active-date matching
// (exact instant equality) tolerates because writers and readers share it.
const REQUESTED_TZ = process.env.SCHOOL_TZ || "Asia/Kolkata";

// Validate at load: a typo in SCHOOL_TZ must not crash the whole API at
// require time. Fall back to UTC loudly so check-ins keep working while the
// operator fixes the value. The zone is read once at module load, so a
// changed value only takes effect after a backend restart.
let SCHOOL_TZ = REQUESTED_TZ;
try {
  new Intl.DateTimeFormat("en-CA", { timeZone: REQUESTED_TZ });
} catch (err) {
  console.error(
    `Invalid SCHOOL_TZ=${JSON.stringify(REQUESTED_TZ)} (${err.message}); falling back to UTC. Fix the value and restart the backend.`,
  );
  SCHOOL_TZ = "UTC";
}

const partsFormatter = new Intl.DateTimeFormat("en-CA", {
  timeZone: SCHOOL_TZ,
  year: "numeric",
  month: "2-digit",
  day: "2-digit",
  hour: "2-digit",
  minute: "2-digit",
  hourCycle: "h23",
});

function schoolParts(date = new Date()) {
  const parts = Object.fromEntries(
    partsFormatter.formatToParts(date).map((p) => [p.type, p.value]),
  );
  return {
    year: Number(parts.year),
    month: Number(parts.month),
    day: Number(parts.day),
    hour: Number(parts.hour),
    minute: Number(parts.minute),
  };
}

// Hour of day (0-23) on the school wall clock.
function schoolHour(date = new Date()) {
  return schoolParts(date).hour;
}

// The instant at which the current school day starts (school midnight),
// for exact-equality matching against stored active/record dates.
function startOfSchoolDay(date = new Date()) {
  const { year, month, day } = schoolParts(date);
  return new Date(zonedMidnightUtcMs(year, month, day));
}

// Exclusive end of the current school day: the next school midnight. A
// fixed +24h is wrong on DST transitions (23h/25h school days) and would
// make re-activation delete a neighbouring day's active dates.
function startOfNextSchoolDay(date = new Date()) {
  const { year, month, day } = schoolParts(date);
  const next = new Date(Date.UTC(year, month - 1, day + 1));
  return new Date(
    zonedMidnightUtcMs(
      next.getUTCFullYear(),
      next.getUTCMonth() + 1,
      next.getUTCDate(),
    ),
  );
}

function zonedMidnightUtcMs(year, month, day) {
  // Midnight on the school wall clock, as a UTC epoch-ms instant.
  const asUtc = Date.UTC(year, month - 1, day);
  const inZone = Object.fromEntries(
    partsFormatter.formatToParts(new Date(asUtc)).map((p) => [p.type, p.value]),
  );
  const zonedAsUtc = Date.UTC(
    Number(inZone.year),
    Number(inZone.month) - 1,
    Number(inZone.day),
    Number(inZone.hour),
    Number(inZone.minute),
  );
  return asUtc - (zonedAsUtc - asUtc);
}

module.exports = {
  SCHOOL_TZ,
  schoolParts,
  schoolHour,
  startOfSchoolDay,
  startOfNextSchoolDay,
};
