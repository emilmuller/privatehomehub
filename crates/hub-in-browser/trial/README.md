# The hub in a browser: the trial

The same page runs in two ways, so that they can be compared: drawn directly in the browser, and as a Linux program on [unkernel](https://github.com/pithings/unkernel). The results are in the document "The hub in a browser".

Set `TRIAL` to a work folder for everything that is built. The trial server listens only on this computer and passes connections to one address, which has to be a test hub.

**Directly in the browser**

```sh
. trial/wasm-env.sh
cargo build --profile web --target wasm32-unknown-unknown -p hub-in-browser --lib
wasm-bindgen --target web --no-typescript --out-dir trial/web $TRIAL/target/wasm32-unknown-unknown/web/hub_in_browser.wasm
node trial/serve.mjs   # http://localhost:8480/web/, with ?gl for WebGL
```

`phone/index.html` is the same page with its own numbers at the bottom, for a phone.

**On unkernel**

```sh
. trial/arm-env.sh     # needs an arm64 sysroot in /opt/arm64/root
cargo build --profile preview --target aarch64-unknown-linux-gnu --bin homehub
python3 trial/mkhub.py $TRIAL/target/aarch64-unknown-linux-gnu/preview/homehub
```

`bench.mjs` measures both in a browser: time to the first picture, frames per second, key presses and memory.
