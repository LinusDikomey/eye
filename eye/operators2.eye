main :: fn {
  a: u8 = 2
  b: u8 = 4
  c: u8 = 130
  println(a == b)
  println(a != b)
  println(a < b)
  println(a >= b)
  println(a == c)
  println(a != c)
  g: u64 = 4294967296
  h: u64 = 0
  println(g == h)
  println(g != h)
  println(g > h)

  # wrapping
  d: u8 = 255
  e: i8 = 127
  println(d + 1 == 0)
  println(e + 1 == -128)
  println(e + 1 < e)
  println(d + 1 < d)

  # negation
  i: i8 = -128
  j: i8 = 5
  k: i32 = -2147483648
  l: i64 = -9223372036854775808
  println(-i)
  println(-j)
  println(-(-i))
  println(-(-j))
  println(-i == i)
  println(-k)
  println(-l)
  println(-j < 0)

  # i16 and u16
  m: i16 = -32768
  n: i16 = 32767
  o: u16 = 65535
  p: u16 = 32768
  println(m - 1)
  println(n + 1)
  println(n * n)
  println(m / 3)
  println(m % 10)
  println(m < n)
  println(o + 2)
  println(o * o)
  println(p / 3)
  println(p % 10)
  println(p < o)
  println(p > 32767)

  q: i32 = 2147483647
  r: u32 = 2147483648
  s: u32 = 4294967295
  println(k - 1)
  println(q * 2)
  println(k / 10)
  println(k % 10)
  println(k < q)
  println(r + r)
  println(r / 10)
  println(r % 10)
  println(r < s)
  println(r > 2147483647)

  # 64 bit
  t: i64 = 9223372036854775807
  u: u64 = 9223372036854775808
  v: u64 = 18446744073709551615
  println(l - 1)
  println(t * t)
  println(l / 10)
  println(l % 10)
  println(l < t)
  println(u + u)
  println(u / 10)
  println(v % 1000)
  println(u < v)
  println(u > 9223372036854775807)
  println(h - 1 == v)

  # MIN / -1
  w: i8 = -1
  x: i16 = -1
  y: i32 = -1
  z: i64 = -1
  println(i / w)
  println(i % w)
  println(m / x)
  println(m % x)
  println(k / y)
  println(k % y)
  println(l / z)
  println(l % z)

  # chaining
  println((d + 1) / 2)
  println((d + d) / 2)
  println((e + e) / 2)
  println((e + e) % 5)
  println((a - b) / 2)
  println((a - b) % 7)
  println((n + n) / 2)
  println((s + s) / 2)
  println((i - 1) / 2)
  println((e * e) + (e * 2))
}
