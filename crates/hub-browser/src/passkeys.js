// Passkeys for a browser that runs on the hub, where nobody is there to touch anything. This runs in the page itself. If it is
// `on`, whoever signs in is asked on the device in front of them, and the page gets the answer as from any other browser.
// Otherwise it hears at once that there is none, and shows another way.
(on => {
    const { CredentialsContainer: Container, PublicKeyCredential: Key, AuthenticatorAssertionResponse: Response } = window;
    if (!Container || !Key || !Response) return;
    const known = '__hubPasskey';
    const refuse = () => Promise.reject(new DOMException('The operation either timed out or was not allowed.', 'NotAllowedError'));

    const to_text = source => {
        const bytes = ArrayBuffer.isView(source) ? new Uint8Array(source.buffer, source.byteOffset, source.byteLength) : new Uint8Array(source);
        return btoa(String.fromCharCode(...bytes)).replace(/\+/g, '-').replace(/\//g, '_').replace(/=+$/, '');
    };
    const to_bytes = text => Uint8Array.from(atob(text.replace(/-/g, '+').replace(/_/g, '/')), sign => sign.charCodeAt(0)).buffer;

    // What the browser itself would give, with the same names in the same places.
    const as_credential = answer => {
        const with_values = (kind, values) => Object.create(kind.prototype,
            Object.fromEntries(Object.entries(values).map(([name, value]) => [name, { value, enumerable: true }])));
        const response = with_values(Response, {
            clientDataJSON: new TextEncoder().encode(answer.client_data).buffer, authenticatorData: to_bytes(answer.authenticator_data),
            signature: to_bytes(answer.signature), userHandle: answer.user ? to_bytes(answer.user) : null,
        });
        const plain = {
            id: answer.credential_id, rawId: answer.credential_id, type: 'public-key', authenticatorAttachment: 'cross-platform',
            clientExtensionResults: {}, response: {
                clientDataJSON: to_text(response.clientDataJSON), authenticatorData: answer.authenticator_data,
                signature: answer.signature, ...answer.user ? { userHandle: answer.user } : {},
            },
        };
        return with_values(Key, {
            id: answer.credential_id, rawId: to_bytes(answer.credential_id), type: 'public-key', response,
            authenticatorAttachment: 'cross-platform', getClientExtensionResults: () => ({}), toJSON: () => plain,
        });
    };

    const waiting = new Map();
    let last = 0;
    const ask = ({ publicKey, mediation, signal }) => new Promise((done, fail) => {
        if (signal?.aborted) return fail(signal.reason);
        const id = ++last;
        signal?.addEventListener('abort', () => { waiting.delete(id); fail(signal.reason); });
        // The page only offers them in a list below a field, and there is none here.
        if (mediation === 'conditional') return;
        waiting.set(id, { done, fail });
        window[`${known}Asks`](JSON.stringify({
            id, challenge: to_text(publicKey.challenge), rp_id: publicKey.rpId ?? '', verifies: publicKey.userVerification ?? 'preferred',
            only: (publicKey.allowCredentials ?? []).map(one => to_text(one.id)),
        }));
    });
    Object.defineProperty(window, known, {
        configurable: true, enumerable: false,
        value: (id, answer) => {
            const one = waiting.get(id);
            waiting.delete(id);
            if (answer) one?.done(as_credential(answer)); else one?.fail(new DOMException('Not allowed.', 'NotAllowedError'));
        },
    });

    const put = (name, own) => {
        const real = Container.prototype[name];
        Object.defineProperty(Container.prototype, name, {
            configurable: true, enumerable: true, writable: true,
            value: { [name](options) { return options?.publicKey ? own(options) : real.call(this, options); } }[name],
        });
    };
    put('get', on && window === top ? ask : refuse);
    // New ones are made in a browser of their own.
    put('create', refuse);
    const says = (name, value) => { if (name in Key) Object.defineProperty(Key, name, { configurable: true, writable: true, value: async () => value }); };
    says('isUserVerifyingPlatformAuthenticatorAvailable', on);
    says('isConditionalMediationAvailable', false);
    says('getClientCapabilities', { conditionalCreate: false, conditionalGet: false, hybridTransport: on, passkeyPlatformAuthenticator: on, userVerifyingPlatformAuthenticator: on });
    if (!on) delete window.PublicKeyCredential;
})
