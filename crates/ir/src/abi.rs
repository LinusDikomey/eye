use target::Target;

use crate::{PrimitiveInfo, Type, Types, layout};

/// Check and return if a return value is supposed to be passed via sret pointer
/// (additional first parameter) based on the compilation target.
pub fn is_returned_via_sret(
    _target: &Target,
    types: &Types,
    primitives: &[PrimitiveInfo],
    ty: Type,
) -> bool {
    // TODO: more specific definition. This is enough for now for basic use cases
    // on x86-64/aarch64 and linux/darwin
    layout::type_layout(ty, types, primitives).size > 16
}
