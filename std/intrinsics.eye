
# this is the function responsible for calling compiler intrinsics.
# All available intrinsics are defined in this file via this function.
# Calling this with anything other than a string literal or an unknown intrinsic *will* crash the
# compiler.
intrinsic :: fn[T](s str, ...) -> T extern

eq :: fn[T](l T, r T) -> bool: intrinsic("eq", l, r)
xor :: fn[T](x T, y T) -> T: intrinsic("xor", x, y)

shl :: fn[T](x T, y T) -> T: intrinsic("shl", x, y)
shr :: fn[T](x T, y T) -> T: intrinsic("shr", x, y)

rotate_left :: fn[T](x T, rot T) -> T: intrinsic("rotate_left", x, rot)
rotate_right :: fn[T](x T, rot T) -> T: intrinsic("rotate_right", x, rot)
