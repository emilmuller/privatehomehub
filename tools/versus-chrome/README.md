# Our calls and those of Chrome

Sends the same recording of somebody who talks through the same bad network, once with a call of ours and once with a call of Chrome, and scores what arrives in the same way.

- `versus-chrome ours` is a call of ours. Time is only pretended, except for how long it takes to compress and to open a picture. It uses libaom, like Chrome, because the comparison is about calls and not about graphics cards.
- `versus-chrome wire` is the same network for programs that are real. `chrome.cjs` sends a call of Chrome with itself through it, without and with (`best`) everything that a page can ask Chrome for.
- `score.py` says how late voice and pictures are, how clear the voice is (PESQ and PLCMOS), and how close what was on the screen at each moment is to what was filmed (VMAF, of 100).
- `run.sh` does all of that. The networks are in `src/weather.rs`.

It needs `libaom-dev`, Node with Playwright, an ffmpeg with libvmaf, Python with the packages in `score.py`, the film `niklas_1280_720_30.yuv` from the test data of AOMedia (`storage.googleapis.com/aom-test-data`) and a minute of speech with 48 kHz. Nothing else may run at the same time, because Chrome compresses fewer pictures on a busy computer. `CHANCE=7` gives another network that is as bad, and `RUST_LOG=hub_line=debug` tells what a line thinks.
