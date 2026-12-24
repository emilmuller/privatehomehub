`noble.js` is the part of the cryptography that browsers do not have yet: the key exchange of the chats (X-Wing) and
BLAKE3 for the relay, and Ed25519 for browsers from before 2025. It is made of these packages by Paul Miller, under the
MIT license, and nothing else:

    @noble/curves 2.5.2, @noble/hashes 2.5.1, @noble/post-quantum 0.8.1

To make it again, in an empty folder:

    npm install --ignore-scripts @noble/curves@2.5.2 @noble/hashes@2.5.1 @noble/post-quantum@0.8.1 esbuild@0.28.2
    cat > entry.js <<END
    export { ed25519 } from "@noble/curves/ed25519.js";
    export { blake3 } from "@noble/hashes/blake3.js";
    export { ml_kem768_x25519 as xwing } from "@noble/post-quantum/hybrid.js";
    END
    node node_modules/esbuild/bin/esbuild entry.js --bundle --minify --format=esm --target=es2022 --legal-comments=none --outfile=noble.js
