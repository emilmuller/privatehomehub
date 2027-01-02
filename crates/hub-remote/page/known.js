// The devices whose codes this phone has scanned, so that somebody changes from the TV to the speaker without looking for
// the other page. Only this browser keeps them, in the same way as its history does.

const PLACE = "remotes";
const MOST = 30;

/// By their names. None if the browser keeps nothing, such as in a private window.
export function known() {
  try {
    const all = JSON.parse(localStorage.getItem(PLACE) ?? "[]");
    const isOne = (one) => [one?.id, one?.hash, one?.name].every((value) => typeof value === "string");
    return all.filter(isOne).sort((one, other) => one.name.localeCompare(other.name));
  } catch {
    return [];
  }
}

function keep(all) {
  try {
    localStorage.setItem(PLACE, JSON.stringify(all));
  } catch {
    // Then this phone only has the one that is open.
  }
}

/// A device that has got a new code since isn't there twice.
export function remember(one) {
  const others = known().filter(({ id, device }) => id !== one.id && device !== one.device);
  keep([one, ...others].slice(0, MOST));
}

export function forget(gone) {
  keep(known().filter(({ id }) => id !== gone));
}

/// What to call it here. Two with the same name are told apart by their rooms.
export function label(one, all) {
  const isOnly = all.filter(({ name }) => name === one.name).length < 2;
  return isOnly || !one.room ? one.name : `${one.name}, ${one.room}`;
}
