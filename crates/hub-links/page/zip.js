// Puts files into one ZIP file while they arrive, without making them smaller, because photos and videos already are.
// Nothing has to be in memory as a whole, so it can be as large as it likes.

const TABLE = Uint32Array.from({ length: 256 }, (_, n) => {
  for (let bit = 0; bit < 8; bit++) n = n & 1 ? (n >>> 1) ^ 0xedb88320 : n >>> 1;
  return n;
});

function checksum(bytes, crc) {
  crc = ~crc;
  for (let at = 0; at < bytes.length; at++) crc = TABLE[(crc ^ bytes[at]) & 0xff] ^ (crc >>> 8);
  return ~crc >>> 0;
}

/** Numbers of 2, 4 or 8 bytes behind each other, the smallest part of each first. */
function numbers(...all) {
  const bytes = new DataView(new ArrayBuffer(all.reduce((sum, [size]) => sum + size, 0)));
  let at = 0;
  for (const [size, value] of all) {
    if (size === 2) bytes.setUint16(at, value, true);
    else if (size === 4) bytes.setUint32(at, value, true);
    else bytes.setBigUint64(at, BigInt(value), true);
    at += size;
  }
  return new Uint8Array(bytes.buffer);
}

const LARGE = 0xffffffff;
const MANY = 0xffff;
/** The name is in UTF-8, and what a file adds up to follows it. */
const FLAGS = 0x0808;

function when(date) {
  const year = Math.min(Math.max(date.getFullYear(), 1980), 2107) - 1980;
  const time = (date.getHours() << 11) | (date.getMinutes() << 5) | (date.getSeconds() >> 1);
  return [
    [2, time],
    [2, (year << 9) | ((date.getMonth() + 1) << 5) | date.getDate()],
  ];
}

/** Two files of the same name in a folder would end up as one. */
function namesOf(files) {
  const taken = new Set();
  return files.map(({ name }) => {
    const dot = name.lastIndexOf(".");
    const [stem, end] = dot > name.lastIndexOf("/") + 1 ? [name.slice(0, dot), name.slice(dot)] : [name, ""];
    let own = name;
    for (let count = 2; taken.has(own.toLowerCase()); count++) own = `${stem} (${count})${end}`;
    taken.add(own.toLowerCase());
    return own;
  });
}

/** `files` are `{ name, date, open }`. `open` returns what is in it as a stream, and is called once it is its turn. */
export async function* zip(files) {
  const text = new TextEncoder();
  const list = [];
  let at = 0;
  const names = namesOf(files);
  for (const [index, { date, open }] of files.entries()) {
    const name = text.encode(names[index]);
    const about = [[2, FLAGS], [2, 0], ...when(date)];
    const begins = at;
    const head = numbers([4, 0x04034b50], [2, 45], ...about, [4, 0], [4, 0], [4, 0], [2, name.length], [2, 0]);
    yield head;
    yield name;
    let [crc, size] = [0, 0];
    const reader = (await open()).getReader();
    try {
      for (let next; !(next = await reader.read()).done; ) {
        crc = checksum(next.value, crc);
        size += next.value.length;
        yield next.value;
      }
    } finally {
      reader.cancel().catch(() => {});
    }
    const wide = size >= LARGE ? 8 : 4;
    const ends = numbers([4, 0x08074b50], [4, crc], [wide, size], [wide, size]);
    yield ends;
    at += head.length + name.length + size + ends.length;

    const isFar = size >= LARGE || begins >= LARGE;
    const more = isFar ? numbers([2, 1], [2, 24], [8, size], [8, size], [8, begins]) : new Uint8Array(0);
    const said = (value) => [4, isFar ? LARGE : value];
    list.push(
      numbers([4, 0x02014b50], [2, 45], [2, 45], ...about, [4, crc], said(size), said(size), [2, name.length]),
      numbers([2, more.length], [2, 0], [2, 0], [2, 0], [4, 0], said(begins)),
      name,
      more,
    );
  }
  const length = list.reduce((sum, part) => sum + part.length, 0);
  yield* list;
  const count = files.length;
  if (count >= MANY || at >= LARGE || length >= LARGE) {
    yield numbers([4, 0x06064b50], [8, 44], [2, 45], [2, 45], [4, 0], [4, 0], [8, count], [8, count], [8, length], [8, at]);
    yield numbers([4, 0x07064b50], [4, 0], [8, at + length], [4, 1]);
  }
  const few = Math.min(count, MANY);
  const [long, far] = [Math.min(length, LARGE), Math.min(at, LARGE)];
  yield numbers([4, 0x06054b50], [2, 0], [2, 0], [2, few], [2, few], [4, long], [4, far], [2, 0]);
}

/** Something that gives bytes one after the other, as a stream that only goes on once somebody reads it. */
export function streamOf(parts) {
  return new ReadableStream(
    {
      async pull(to) {
        const { done, value } = await parts.next();
        if (done) to.close();
        else to.enqueue(value);
      },
      cancel: () => parts.return(),
    },
    { highWaterMark: 0 },
  );
}
