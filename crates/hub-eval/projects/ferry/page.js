import { next, wait } from "./next.js";

const time = document.getElementById("time");
const car = document.getElementById("car");
const list = document.getElementById("ferries");

function show() {
  const ferries = next(time.value, car.checked);
  list.replaceChildren(
    ...ferries.map((ferry) => {
      const line = document.createElement("li");
      line.append(`${ferry.leaves} ${ferry.boat}`, " ", wait(time.value, ferry));
      return line;
    }),
  );
}

time.value = new Date().toTimeString().slice(0, 5);
time.addEventListener("input", show);
car.addEventListener("change", show);
show();
