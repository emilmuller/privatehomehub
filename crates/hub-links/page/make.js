// Puts elements together. Names of files and people only ever become text.

export function make(kind, { on = {}, ...what } = {}, ...inside) {
  const element = document.createElement(kind);
  for (const [name, value] of Object.entries(what)) {
    if (value === undefined || value === false) continue;
    if (name === "class") element.className = value;
    else if (name in element && typeof value !== "string") element[name] = value;
    else element.setAttribute(name, value === true ? "" : value);
  }
  for (const [name, then] of Object.entries(on)) element.addEventListener(name, then);
  element.append(...inside.filter((one) => one || one === 0));
  return element;
}

export function icon(name) {
  const svg = document.createElementNS("http://www.w3.org/2000/svg", "svg");
  const use = document.createElementNS("http://www.w3.org/2000/svg", "use");
  use.setAttribute("href", `icons.svg#${name}`);
  svg.setAttribute("aria-hidden", "true");
  svg.append(use);
  return svg;
}
