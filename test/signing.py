"""Made-up feeds are signed here, for the tests of what updates itself (mac.py updates, updates.py)."""
import hashlib


def signed(seed, text):
    """Ed25519 as RFC 8032 has it: the public half, and the signature of `text`. For made-up keys: it isn't careful of time."""
    p, L = 2**255 - 19, 2**252 + 27742317777372353535851937790883648493
    d = -121665 * pow(121666, -1, p) % p
    H = lambda b: hashlib.sha512(b).digest()

    def add(a, b):
        (x1, y1), (x2, y2) = a, b
        k = d * x1 * x2 * y1 * y2 % p
        return (x1 * y2 + x2 * y1) * pow(1 + k, -1, p) % p, (y1 * y2 + x1 * x2) * pow(1 - k, -1, p) % p

    def times(n, a):
        out = (0, 1)
        while n:
            if n & 1:
                out = add(out, a)
            a, n = add(a, a), n >> 1
        return out

    def packed(a): return (a[1] | (a[0] & 1) << 255).to_bytes(32, "little")

    y = 4 * pow(5, -1, p) % p
    xx = (y * y - 1) * pow(d * y * y + 1, -1, p) % p
    x = pow(xx, (p + 3) // 8, p)
    if x * x % p != xx:
        x = x * pow(2, (p - 1) // 4, p) % p
    base = (x if x % 2 == 0 else p - x, y)
    h = H(seed)
    a = int.from_bytes(h[:32], "little") & ((1 << 254) - 8) | 1 << 254
    public = packed(times(a, base))
    r = int.from_bytes(H(h[32:] + text), "little") % L
    at = packed(times(r, base))
    s = (r + int.from_bytes(H(at + public + text), "little") * a) % L
    return public, at + s.to_bytes(32, "little")
