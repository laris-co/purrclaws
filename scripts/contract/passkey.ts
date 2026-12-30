// A passkey in software, for the sign-in cases: it answers a WebAuthn challenge the way a phone does (ES256, no
// attestation), so a server's passkey code is really run. Used by the tests only; the seeded private key opens nothing.
import { createHash } from "node:crypto";

const b64u = (b: Uint8Array | ArrayBuffer | string) => Buffer.from(b as Uint8Array).toString("base64url");
const sha = (b: Uint8Array | string) => createHash("sha256").update(b).digest();
type Jwk = { kty: string; crv: string; x: string; y: string; d: string };
export type Passkey = { id: string; privateKey: Jwk };

/** CBOR, as far as a passkey needs it: small and negative integers, bytes, text, maps */
function cbor(v: number | string | Uint8Array | Map<number | string, unknown>): Buffer {
  const head = (major: number, n: number) => (n < 24 ? Buffer.from([(major << 5) | n]) : n < 256 ? Buffer.from([(major << 5) | 24, n]) : Buffer.from([(major << 5) | 25, n >> 8, n & 255]));
  if (typeof v === "number") return v >= 0 ? head(0, v) : head(1, -1 - v);
  if (typeof v === "string") return Buffer.concat([head(3, Buffer.byteLength(v)), Buffer.from(v)]);
  if (v instanceof Map) return Buffer.concat([head(5, v.size), ...[...v].flatMap(([k, x]) => [cbor(k), cbor(x as never)])]);
  return Buffer.concat([head(2, v.length), Buffer.from(v)]);
}
const coseKey = (k: Jwk) => cbor(new Map<number, unknown>([[1, 2], [3, -7], [-1, 1], [-2, Buffer.from(k.x, "base64url")], [-3, Buffer.from(k.y, "base64url")]]));

/** a new key: what the phone keeps (id, privateKey) and what the server keeps (publicKey, COSE) */
export async function newPasskey(): Promise<Passkey & { publicKey: string }> {
  const pair = (await crypto.subtle.generateKey({ name: "ECDSA", namedCurve: "P-256" }, true, ["sign", "verify"])) as CryptoKeyPair;
  const { kty, crv, x, y, d } = (await crypto.subtle.exportKey("jwk", pair.privateKey)) as unknown as Jwk;
  const privateKey = { kty, crv, x, y, d };
  return { id: b64u(crypto.getRandomValues(new Uint8Array(16))), privateKey, publicKey: b64u(coseKey(privateKey)) };
}

const client = (type: string, challenge: string, origin: string) => Buffer.from(JSON.stringify({ type, challenge, origin, crossOrigin: false }));
// the signature as WebAuthn wants it: two numbers in DER
function der(raw: Uint8Array): Buffer {
  const int = (b: Uint8Array) => {
    let i = 0;
    while (i < b.length - 1 && b[i] === 0) i++;
    const s = b.subarray(i);
    return Buffer.concat([Buffer.from([2, s.length + (s[0] & 128 ? 1 : 0), ...(s[0] & 128 ? [0] : [])]), s]);
  };
  const body = Buffer.concat([int(raw.subarray(0, 32)), int(raw.subarray(32))]);
  return Buffer.concat([Buffer.from([0x30, body.length]), body]);
}

/** the answer to "add a passkey" (navigator.credentials.create) */
export function register(k: Passkey, o: { challenge: string; rpId: string; origin: string }) {
  const id = Buffer.from(k.id, "base64url");
  const auth = Buffer.concat([sha(o.rpId), Buffer.from([0x45, 0, 0, 0, 0]), Buffer.alloc(16), Buffer.from([0, id.length]), id, coseKey(k.privateKey)]);
  return {
    id: k.id, rawId: k.id, type: "public-key", clientExtensionResults: {}, authenticatorAttachment: "platform",
    response: { clientDataJSON: b64u(client("webauthn.create", o.challenge, o.origin)), attestationObject: b64u(cbor(new Map<string, unknown>([["fmt", "none"], ["attStmt", new Map()], ["authData", auth]]))), transports: ["internal"] },
  };
}

/** the answer to "sign in with a passkey" (navigator.credentials.get) */
export async function assert(k: Passkey, o: { challenge: string; rpId: string; origin: string; counter?: number }) {
  const auth = Buffer.concat([sha(o.rpId), Buffer.from([0x05, 0, 0, 0, o.counter ?? 1])]);
  const data = client("webauthn.get", o.challenge, o.origin);
  const key = await crypto.subtle.importKey("jwk", { ...k.privateKey, ext: true }, { name: "ECDSA", namedCurve: "P-256" }, false, ["sign"]);
  const raw = new Uint8Array(await crypto.subtle.sign({ name: "ECDSA", hash: "SHA-256" }, key, Buffer.concat([auth, sha(data)])));
  return {
    id: k.id, rawId: k.id, type: "public-key", clientExtensionResults: {}, authenticatorAttachment: "platform",
    response: { clientDataJSON: b64u(data), authenticatorData: b64u(auth), signature: b64u(der(raw)) },
  };
}
