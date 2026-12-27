// Dates, sizes and numbers, as the app writes them.

const language = navigator.language.startsWith("en") ? navigator.language : "en-GB";
const dates = (how) => new Intl.DateTimeFormat(language, how);
const day = dates({ day: "numeric", month: "long", year: "numeric" });
const moment = dates({ day: "numeric", month: "long", year: "numeric", hour: "2-digit", minute: "2-digit" });
const short = dates({ day: "numeric", month: "short", year: "numeric" });

export const dayOf = (date) => day.format(new Date(date));
export const momentOf = (date) => moment.format(new Date(date));
export const shortDayOf = (date) => short.format(new Date(date));

/** Such as “12 – 18 July 2026”. */
export const spanOf = (from, to) => day.formatRange(new Date(from), new Date(to));

export function sizeOf(bytes) {
  const units = ["bytes", "KB", "MB", "GB", "TB"];
  let unit = 0;
  while (bytes >= 1000 && unit < units.length - 1) {
    bytes /= 1000;
    unit++;
  }
  const digits = unit > 1 && bytes < 10 ? 1 : 0;
  return `${bytes.toLocaleString(language, { maximumFractionDigits: digits })} ${units[unit]}`;
}

export const count = (many, one, more = `${one}s`) => `${many.toLocaleString(language)} ${many === 1 ? one : more}`;

export function lengthOf(seconds) {
  const all = Math.round(seconds);
  const [hours, minutes] = [Math.floor(all / 3600), Math.floor(all / 60) % 60];
  const two = (number) => String(number).padStart(2, "0");
  return hours ? `${hours}:${two(minutes)}:${two(all % 60)}` : `${minutes}:${two(all % 60)}`;
}
