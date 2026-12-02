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
const SCHOOL_TZ = process.env.SCHOOL_TZ || "Asia/Kolkata";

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
  return new Date(asUtc - (zonedAsUtc - asUtc));
}

module.exports = { SCHOOL_TZ, schoolParts, schoolHour, startOfSchoolDay };
