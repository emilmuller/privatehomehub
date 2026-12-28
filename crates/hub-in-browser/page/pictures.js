// Reads pictures for the app, on a thread of its own. A page has only one for everything else, and that would stand still
// for as long as this takes.
//
// It gets the file of a picture, and answers with the pixels, blue first as the graphics card wants them. Or it gets where
// the hub has one and how many pixels it should fill, and answers with a picture of the browser. That one goes to the
// graphics card without taking up memory of the app.

/// The part of a picture that can be seen when it fills this many pixels: from the left, from the top, and its size.
function part({ width, height }, [wide, high]) {
  const zoom = Math.max(wide / width, high / height);
  const [across, down] = [wide / zoom, high / zoom];
  return [(width - across) / 2, (height - down) / 2, across, down];
}

async function fetched(from, fill) {
  const answer = await fetch(from, { priority: "low" });
  if (!answer.ok) throw new Error(`there is no ${from} (${answer.status})`);
  const whole = await createImageBitmap(await answer.blob());
  const [left, top, across, down] = part(whole, fill);
  // More pixels than it has don't make it any sharper.
  const width = Math.max(1, Math.round(Math.min(across, fill[0])));
  const height = Math.max(1, Math.round(Math.min(down, fill[1])));
  const paper = new OffscreenCanvas(width, height);
  const context = paper.getContext("2d", { alpha: false });
  context.imageSmoothingQuality = "high";
  context.drawImage(whole, left, top, across, down, 0, 0, width, height);
  const seen = [left / whole.width, top / whole.height, across / whole.width, down / whole.height];
  whole.close();
  const picture = paper.transferToImageBitmap();
  return [{ picture, seen }, picture];
}

async function read(file) {
  const picture = await createImageBitmap(new Blob([file]));
  const { width, height } = picture;
  const paper = new OffscreenCanvas(width, height).getContext("2d", { willReadFrequently: true });
  paper.drawImage(picture, 0, 0);
  picture.close();
  const { buffer } = paper.getImageData(0, 0, width, height).data;
  const pixels = new Uint32Array(buffer);
  for (let at = 0; at < pixels.length; at++) {
    const pixel = pixels[at];
    pixels[at] = (pixel & 0xff00ff00) | ((pixel & 0xff) << 16) | ((pixel >>> 16) & 0xff);
  }
  return [{ width, height, buffer }, buffer];
}

onmessage = async ({ data: { id, from, fill } }) => {
  try {
    const [answer, goes] = await (fill ? fetched(from, fill) : read(from));
    postMessage({ id, ...answer }, [goes]);
  } catch (error) {
    postMessage({ id, error: String(error) });
  }
};
