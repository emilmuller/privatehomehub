// Browsers slow down the clock of a page that nobody looks at, but not that of a worker. Somebody who waits in another
// tab should not be forgotten.
setInterval(() => postMessage(null), 300);
