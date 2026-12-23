mod arith;

pub use arith::{Arith, ArithIntBinOp};

use std::num::NonZeroU64;

use crate::{Parameter, instructions, primitives};

primitives! {
    I1 = 1
    I8 = 1
    I16 = 2
    I32 = 4
    I64 = 8
    I128 = 16
    U8 = 1
    U16 = 2
    U32 = 4
    U64 = 8
    U128 = 16
    F32 = 4
    F64 = 8
    Ptr = 8
}
impl Primitive {
    pub fn bit_size(self) -> NonZeroU64 {
        NonZeroU64::new(match self {
            Self::I1 => 1,
            Self::I8 | Self::U8 => 8,
            Self::I16 | Self::U16 => 16,
            Self::I32 | Self::U32 | Self::F32 => 32,
            // FIXME(target ptr size)
            Self::I64 | Self::U64 | Self::F64 | Self::Ptr => 64,
            Self::I128 | Self::U128 => 128,
        })
        .unwrap()
    }

    pub fn byte_size(self) -> NonZeroU64 {
        NonZeroU64::new(match self {
            Self::I1 | Self::I8 | Self::U8 => 1,
            Self::I16 | Self::U16 => 2,
            Self::I32 | Self::U32 | Self::F32 => 4,
            // FIXME(target ptr size)
            Self::I64 | Self::U64 | Self::F64 | Self::Ptr => 8,
            Self::I128 | Self::U128 => 16,
        })
        .unwrap()
    }

    pub fn is_int(self) -> bool {
        self.is_signed_int() || self.is_unsigned_int()
    }

    pub fn is_signed_int(self) -> bool {
        matches!(
            self,
            Self::I1 | Self::I8 | Self::I16 | Self::I32 | Self::I64
        )
    }

    pub fn is_unsigned_int(self) -> bool {
        matches!(self, Self::U8 | Self::U16 | Self::U32 | Self::U64)
    }

    pub fn is_float(self) -> bool {
        matches!(self, Self::F32 | Self::F64)
    }

    #[must_use]
    /// returns the unsigned integer type of the same size
    pub fn into_unsigned(self) -> Self {
        match self {
            Self::I1 | Self::I8 | Self::U8 => Self::U8,
            Self::I16 | Self::U16 => Self::U16,
            Self::I32 | Self::U32 | Self::F32 => Self::U32,
            // FIXME(target ptr size)
            Self::I64 | Self::U64 | Self::F64 | Self::Ptr => Self::U64,
            Self::I128 | Self::U128 => Self::U128,
        }
    }
}

pub fn register_all(env: &mut crate::Environment) {
    env.get_dialect_module::<Arith>();
    env.get_dialect_module::<Tuple>();
    env.get_dialect_module::<Mem>();
    env.get_dialect_module::<Cf>();
}

instructions! {
    Tuple "tuple" TupleInsts

    MemberValue tuple: Ref element: Int32 !pure;
    InsertMember tuple: Ref element: Int32 value: Ref !pure;
}

instructions! {
    Mem "mem" MemInsts

    Decl ty: TypeId !pure;
    Load ptr: Ref !pure;
    Store ptr: Ref value: Ref => unit;
    MemberPtr ptr: Ref ty: TypeId idx: Int32 !pure;
    IntToPtr value: Ref !pure;
    PtrToInt value: Ref !pure;
    Global global: GlobalId !pure;
    ArrayIndex array_ptr: Ref elem_ty: TypeId a: Ref !pure;
    /// interprets the offset as i64
    Offset ptr: Ref offset: Int !pure;
    FunctionPtr function: FunctionId !pure;
    CallPtr ptr: Ref !varargs = Some(Parameter::Ref);
}

instructions! {
    Cf "cf" CfInsts

    Goto<'a> target: BlockTarget<'a> !terminator => unit;
    Branch cond: Ref on_true: BlockTarget<'static> on_false: BlockTarget<'static> !terminator => unit;
    Ret value: Ref !terminator => unit;
}
