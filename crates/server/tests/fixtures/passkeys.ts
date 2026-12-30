// Writes passkeys.json beside it: answers of made-up passkeys, one per kind of key, that the Bun server's own library
// accepted, with the key and counter it would have kept. crates/server must read them the same way.
//   bun crates/server/tests/fixtures/passkeys.ts
import { generateAuthenticationOptions, generateRegistrationOptions, verifyAuthenticationResponse, verifyRegistrationResponse } from "@simplewebauthn/server";
import { createHash } from "node:crypto";
import { join } from "node:path";

const rp = "purr.example", origin = "https://purr.example";
const b64u = (b: Uint8Array | ArrayBuffer | string) => Buffer.from(b as Uint8Array).toString("base64url");
const bytes = (s: string) => Buffer.from(s, "base64url");
const sha = (b: Uint8Array | string) => createHash("sha256").update(b).digest();
type Cbor = number | string | Uint8Array | Map<number | string, unknown>;
function cbor(v: Cbor): Buffer {
  const head = (major: number, n: number) => (n < 24 ? Buffer.from([(major << 5) | n]) : n < 256 ? Buffer.from([(major << 5) | 24, n]) : Buffer.from([(major << 5) | 25, n >> 8, n & 255]));
  if (typeof v === "number") return v >= 0 ? head(0, v) : head(1, -1 - v);
  if (typeof v === "string") return Buffer.concat([head(3, Buffer.byteLength(v)), Buffer.from(v)]);
  if (v instanceof Map) return Buffer.concat([head(5, v.size), ...[...v].flatMap(([k, x]) => [cbor(k), cbor(x as Cbor)])]);
  return Buffer.concat([head(2, v.length), Buffer.from(v)]);
}
// two numbers in DER, as a device signs with a curve
function der(raw: Uint8Array): Buffer {
  const int = (b: Uint8Array) => {
    let i = 0;
    while (i < b.length - 1 && b[i] === 0) i++;
    const s = b.subarray(i), pad = s[0] & 128 ? [0] : [];
    return Buffer.concat([Buffer.from([2, s.length + pad.length, ...pad]), s]);
  };
  const body = Buffer.concat([int(raw.subarray(0, raw.length / 2)), int(raw.subarray(raw.length / 2))]);
  return Buffer.concat([Buffer.from([0x30, body.length]), body]);
}
const curve = (name: string, hash: string, alg: number, crv: number) => ({
  make: { name: "ECDSA", namedCurve: name }, sign: { name: "ECDSA", hash }, der: true,
  cose: (k: JsonWebKey) => new Map<number, Cbor>([[1, 2], [3, alg], [-1, crv], [-2, bytes(k.x!)], [-3, bytes(k.y!)]]),
});
const KINDS = {
  ES256: curve("P-256", "SHA-256", -7, 1),
  ES384: curve("P-384", "SHA-384", -35, 2),
  EdDSA: { make: { name: "Ed25519" }, sign: { name: "Ed25519" }, der: false, cose: (k: JsonWebKey) => new Map<number, Cbor>([[1, 1], [3, -8], [-1, 6], [-2, bytes(k.x!)]]) },
  RS256: {
    make: { name: "RSASSA-PKCS1-v1_5", hash: "SHA-256", modulusLength: 2048, publicExponent: new Uint8Array([1, 0, 1]) }, sign: { name: "RSASSA-PKCS1-v1_5" }, der: false,
    cose: (k: JsonWebKey) => new Map<number, Cbor>([[1, 3], [3, -257], [-1, bytes(k.n!)], [-2, bytes(k.e!)]]),
  },
};

const out: unknown[] = [];
for (const [kind, k] of Object.entries(KINDS))
  for (const fmt of ["none", "packed"] as const) {
    const pair = (await crypto.subtle.generateKey(k.make as never, true, ["sign", "verify"])) as CryptoKeyPair;
    const cose = cbor(k.cose(await crypto.subtle.exportKey("jwk", pair.publicKey)));
    const sign = async (data: Uint8Array) => {
      const s = new Uint8Array(await crypto.subtle.sign(k.sign as never, pair.privateKey, data as never));
      return k.der ? der(s) : Buffer.from(s);
    };
    const id = Buffer.from(crypto.getRandomValues(new Uint8Array(32)));
    const client = (type: string, challenge: string) => Buffer.from(JSON.stringify({ type, challenge, origin, crossOrigin: false }));
    // adding it
    const made = await generateRegistrationOptions({ rpName: "purrbot", rpID: rp, userName: "mai", userDisplayName: "Mai", userID: new TextEncoder().encode("u_mai"), attestationType: "none", excludeCredentials: [], authenticatorSelection: { residentKey: "required", userVerification: "preferred" } });
    const c1 = client("webauthn.create", made.challenge);
    const auth1 = Buffer.concat([sha(rp), Buffer.from([0x45, 0, 0, 0, 7]), Buffer.alloc(16), Buffer.from([0, id.length]), id, cose]);
    const alg = k.cose(await crypto.subtle.exportKey("jwk", pair.publicKey)).get(3)!;
    const statement = fmt === "none" ? new Map() : new Map<string, Cbor>([["alg", alg], ["sig", await sign(Buffer.concat([auth1, sha(c1)]))]]);
    const added = {
      id: b64u(id), rawId: b64u(id), type: "public-key", clientExtensionResults: {}, authenticatorAttachment: "platform",
      response: { clientDataJSON: b64u(c1), attestationObject: b64u(cbor(new Map<string, unknown>([["fmt", fmt], ["attStmt", statement], ["authData", auth1]]))), transports: ["internal", "hybrid"] },
    };
    const r = await verifyRegistrationResponse({ response: added as never, expectedChallenge: made.challenge, expectedOrigin: origin, expectedRPID: rp, requireUserVerification: false });
    if (!r.verified) throw new Error(`${kind} ${fmt}: the library did not take the new key`);
    const kept = r.registrationInfo.credential;
    // signing in with it
    const asked = await generateAuthenticationOptions({ rpID: rp, userVerification: "preferred" });
    const c2 = client("webauthn.get", asked.challenge);
    const auth2 = Buffer.concat([sha(rp), Buffer.from([0x05, 0, 0, 0, 9])]);
    const used = {
      id: b64u(id), rawId: b64u(id), type: "public-key", clientExtensionResults: {},
      response: { clientDataJSON: b64u(c2), authenticatorData: b64u(auth2), signature: b64u(await sign(Buffer.concat([auth2, sha(c2)]))), userHandle: b64u("u_mai") },
    };
    const v = await verifyAuthenticationResponse({ response: used as never, expectedChallenge: asked.challenge, expectedOrigin: origin, expectedRPID: rp, credential: { ...kept } });
    if (!v.verified) throw new Error(`${kind} ${fmt}: the library did not take the sign-in`);
    out.push({ kind, fmt, challenge: made.challenge, added, kept: { id: kept.id, publicKey: b64u(kept.publicKey), counter: kept.counter, transports: kept.transports }, signInChallenge: asked.challenge, used, counter: v.authenticationInfo.newCounter });
    if (out.length === 1) console.log(JSON.stringify(made, null, 1), JSON.stringify(asked));
  }
await Bun.write(join(import.meta.dir, "passkeys.json"), JSON.stringify({ rp, origin, user: "u_mai", keys: out }, null, 1) + "\n");
console.log(`${out.length} passkeys written`);
