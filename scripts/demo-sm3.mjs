/**
 * SM3 (GB/T 32905-2016) in pure JS, used to compute controlled-document
 * content hashes exactly like the Rust kernel does.
 */

const IV = [
  0x7380166f, 0x4914b2b9, 0x172442d7, 0xda8a0600, 0xa96f30bc, 0x163138aa, 0xe38dee4d, 0xb0fb0e4e,
]

const rotl = (x, n) => ((x << n) | (x >>> (32 - n))) >>> 0
const add = (...xs) => xs.reduce((acc, x) => (acc + x) >>> 0, 0)

function expand(block) {
  const w = new Array(68)
  for (let i = 0; i < 16; i += 1) {
    w[i] =
      ((block[i * 4] << 24) |
        (block[i * 4 + 1] << 16) |
        (block[i * 4 + 2] << 8) |
        block[i * 4 + 3]) >>>
      0
  }
  for (let j = 16; j < 68; j += 1) {
    const x = w[j - 16] ^ w[j - 9] ^ rotl(w[j - 3], 15)
    w[j] = (x ^ rotl(x, 15) ^ rotl(x, 23) ^ rotl(w[j - 13], 7) ^ w[j - 6]) >>> 0
  }
  return w
}

function compress(v, block) {
  const w = expand(block)
  let [a, b, c, d, e, f, g, h] = v
  for (let j = 0; j < 64; j += 1) {
    const t = j < 16 ? 0x79cc4519 : 0x7a879d8a
    const ss1 = rotl(add(rotl(a, 12), e, rotl(t, j % 32)), 7)
    const ss2 = (ss1 ^ rotl(a, 12)) >>> 0
    const ff = j < 16 ? a ^ b ^ c : (a & b) | (a & c) | (b & c)
    const gg = j < 16 ? e ^ f ^ g : (e & f) | (~e & g)
    const tt1 = add(ff, d, ss2, w[j] ^ w[j + 4])
    const tt2 = add(gg, h, ss1, w[j])
    d = c
    c = rotl(b, 9)
    b = a
    a = tt1
    h = g
    g = rotl(f, 19)
    f = e
    e = (tt2 ^ rotl(tt2, 9) ^ rotl(tt2, 17)) >>> 0
  }
  return v.map((x, i) => (x ^ [a, b, c, d, e, f, g, h][i]) >>> 0)
}

/** @param {string|Uint8Array} input */
export function sm3Hex(input) {
  const bytes =
    typeof input === 'string' ? new TextEncoder().encode(input) : input
  const bitLength = bytes.length * 8
  const padded = new Uint8Array(((bytes.length + 8) >> 6 << 6) + 64)
  padded.set(bytes)
  padded[bytes.length] = 0x80
  const view = new DataView(padded.buffer)
  view.setUint32(padded.length - 4, bitLength >>> 0, false)
  view.setUint32(padded.length - 8, Math.floor(bitLength / 0x100000000), false)

  let v = IV.slice()
  for (let offset = 0; offset < padded.length; offset += 64) {
    v = compress(v, padded.subarray(offset, offset + 64))
  }
  return v.map((x) => x.toString(16).padStart(8, '0')).join('')
}

const vector = sm3Hex('abc')
const expected = '66c7f0f462eeedd9d1f2d46bdc10e4e24167c4875cf2f7a2297da02b8f4ba8e0'
if (vector !== expected) {
  throw new Error(`SM3 self-test failed: ${vector} != ${expected}`)
}