import { TIMETABLE } from "./timetable.js";

// The next three that somebody can still catch.
export function next(now, withCar) {
  return TIMETABLE.filter((ferry) => ferry.leaves >= now && (!withCar || ferry.cars)).slice(0, 3);
}

export function wait(now, ferry) {
  const minutes = toMinutes(ferry.leaves) - toMinutes(now);
  const hours = Math.floor(minutes / 60);
  return hours > 0 ? `in ${hours} h ${minutes % 60} min` : `in ${minutes} min`;
}

function toMinutes(time) {
  const [hours, minutes] = time.split(":").map(Number);
  return hours * 60 + minutes;
}
