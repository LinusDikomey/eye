use std.hash.Hash

Foo :: struct {}

Map :: struct[K: Hash] {
  new :: fn -> Map[K]: Map()
  insert :: fn(self *Map[K], value K) {}
}

main :: fn {
  Map.new().insert(Foo())
}
