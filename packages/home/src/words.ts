/** What people read instead of a name in code, such as `Target temperature` for `targetTemperature`. */
export function wordsOf(name: string): string {
  const words = name.replace(/([\p{Ll}\d])(\p{Lu})/gu, "$1 $2").replaceAll("_", " ").toLowerCase();
  return words.charAt(0).toUpperCase() + words.slice(1);
}

export const camelCase = (words: string): string => {
  const parts = words.normalize("NFC").split(/[^\p{L}\p{N}]+/u).filter(Boolean);
  const name = parts.map((part, index) => {
    const small = part === part.toUpperCase() ? part.toLowerCase() : part;
    return index ? small.charAt(0).toUpperCase() + small.slice(1) : small.charAt(0).toLowerCase() + small.slice(1);
  });
  return name.join("");
};
