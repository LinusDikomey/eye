use crate::{Primitive, instructions};

instructions! {
    Arith "arith" ArithInsts

    Int value: Int !pure;
    Float value: Float !pure;

    Neg value: Ref !pure;
    Not value: Ref !pure;

    Add l: Ref r: Ref !pure;
    Sub l: Ref r: Ref !pure;
    Mul l: Ref r: Ref !pure;
    Div l: Ref r: Ref !pure;
    Rem l: Ref r: Ref !pure;

    Or  l: Ref r: Ref !pure;
    And l: Ref r: Ref !pure;

    Eq  l: Ref r: Ref !pure;
    NE  l: Ref r: Ref !pure;
    LT  l: Ref r: Ref !pure;
    GT  l: Ref r: Ref !pure;
    LE  l: Ref r: Ref !pure;
    GE  l: Ref r: Ref !pure;

    Xor l: Ref r: Ref !pure;
    Shl l: Ref r: Ref !pure;
    Shr l: Ref r: Ref !pure;
    Rol l: Ref r: Ref !pure;
    Ror l: Ref r: Ref !pure;

    CastInt value: Ref !pure;
    CastFloat value: Ref !pure;
    CastIntToFloat value: Ref !pure;
    CastFloatToInt value: Ref !pure;
}
impl Arith {
    pub fn fold_neg(p: Primitive, x: u64) -> u64 {
        match p {
            Primitive::I1 => x,
            Primitive::U8 | Primitive::I8 => (x as i8).wrapping_neg() as u64,
            Primitive::U16 | Primitive::I16 => (x as i16).wrapping_neg() as u64,
            Primitive::U32 | Primitive::I32 => (x as i32).wrapping_neg() as u64,
            Primitive::U64 | Primitive::I64 => (x as i64).wrapping_neg() as u64,
            Primitive::U128 | Primitive::I128 => todo!("128-bit ints"),
            Primitive::F32 => (-f32::from_bits(x as u32)).to_bits() as u64,
            Primitive::F64 => (-f64::from_bits(x)).to_bits(),
            _ => unreachable!(),
        }
    }

    pub fn int_binop(self, p: Primitive) -> Option<ArithIntBinOp> {
        if !p.is_int() {
            return None;
        }
        let signed = p.is_signed_int();
        Some(match self {
            Self::Int
            | Self::Float
            | Self::Neg
            | Self::Not
            | Self::CastInt
            | Self::CastFloat
            | Self::CastIntToFloat
            | Self::CastFloatToInt => return None,
            Self::Add => ArithIntBinOp::new(p, |a, b| a.wrapping_add(b))
                .commutative()
                .associative()
                .identity(0),
            Self::Sub => ArithIntBinOp::new(p, |a, b| a.wrapping_sub(b)).rhs_identity(0),
            Self::Mul => ArithIntBinOp::new(p, |a, b| a.wrapping_mul(b))
                .commutative()
                .associative()
                .identity(1),
            Self::Div => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| (a as i64).wrapping_div(b as i64) as u64
                } else {
                    |a, b| a.wrapping_div(b)
                },
            )
            .needs_extension()
            .rhs_identity(1),
            Self::Rem => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| (a as i64).wrapping_rem(b as i64) as u64
                } else {
                    |a, b| a.wrapping_rem(b)
                },
            ),
            Self::Or => ArithIntBinOp::new(p, |a, b| a | b)
                .commutative()
                .associative()
                .identity(0),
            Self::And => ArithIntBinOp::new(p, |a, b| a & b)
                .commutative()
                .identity(u64::MAX),
            Self::Eq => ArithIntBinOp::new(p, |a, b| (a == b) as u64)
                .needs_extension()
                .commutative(),
            Self::NE => ArithIntBinOp::new(p, |a, b| (a != b) as u64)
                .needs_extension()
                .commutative(),
            Self::LT => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| ((a as i64) < b as i64) as u64
                } else {
                    |a, b| (a < b) as u64
                },
            )
            .needs_extension(),
            Self::GT => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| ((a as i64) > b as i64) as u64
                } else {
                    |a, b| (a > b) as u64
                },
            )
            .needs_extension(),
            Self::LE => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| ((a as i64) <= b as i64) as u64
                } else {
                    |a, b| (a <= b) as u64
                },
            )
            .needs_extension(),
            Self::GE => ArithIntBinOp::new(
                p,
                if signed {
                    |a, b| ((a as i64) >= b as i64) as u64
                } else {
                    |a, b| (a >= b) as u64
                },
            )
            .needs_extension(),
            Arith::Xor => ArithIntBinOp::new(p, |a, b| a ^ b)
                .commutative()
                .associative()
                .identity(0),
            Arith::Shl => ArithIntBinOp::new(p, |a, b| a.wrapping_shl(b as u32))
                .needs_extension()
                .rhs_identity(0),
            Arith::Shr => ArithIntBinOp::new(p, |a, b| a.wrapping_shr(b as u32))
                .needs_extension()
                .rhs_identity(0),
            Arith::Rol => ArithIntBinOp::new(
                p,
                match p.byte_size().get() {
                    1 => |a, b| (a as u8).rotate_left(b as u32) as u64,
                    2 => |a, b| (a as u16).rotate_left(b as u32) as u64,
                    4 => |a, b| (a as u32).rotate_left(b as u32) as u64,
                    _ => |a, b| a.rotate_left(b as u32),
                },
            )
            .rhs_identity(0),
            Arith::Ror => ArithIntBinOp::new(
                p,
                match p.byte_size().get() {
                    1 => |a, b| (a as u8).rotate_right(b as u32) as u64,
                    2 => |a, b| (a as u16).rotate_right(b as u32) as u64,
                    4 => |a, b| (a as u32).rotate_right(b as u32) as u64,
                    _ => |a, b| a.rotate_right(b as u32),
                },
            )
            .rhs_identity(0),
        })
    }
}

pub struct ArithIntBinOp {
    ty: Primitive,
    fold: fn(u64, u64) -> u64,
    pub commutative: bool,
    pub associative: bool,
    pub lhs_identity: Option<u64>,
    pub rhs_identity: Option<u64>,
    /// if the operation is evaluated at a higher bit width, it needs the high bits
    /// zero/sign-extended
    needs_extension: bool,
}
impl ArithIntBinOp {
    fn new(ty: Primitive, fold: fn(u64, u64) -> u64) -> Self {
        Self {
            ty,
            fold,
            commutative: false,
            associative: false,
            lhs_identity: None,
            rhs_identity: None,
            needs_extension: false,
        }
    }

    fn commutative(mut self) -> Self {
        self.commutative = true;
        self
    }

    fn associative(mut self) -> Self {
        self.associative = true;
        self
    }

    fn identity(mut self, identity: u64) -> Self {
        self.lhs_identity = Some(identity);
        self.rhs_identity = Some(identity);
        self
    }

    fn rhs_identity(mut self, identity: u64) -> Self {
        self.rhs_identity = Some(identity);
        self
    }

    fn needs_extension(mut self) -> Self {
        self.needs_extension = true;
        self
    }

    pub fn fold(&self, mut a: u64, mut b: u64) -> u64 {
        if self.needs_extension {
            a = extend(self.ty, a);
            b = extend(self.ty, b);
        }
        let r = (self.fold)(a, b);
        match self.ty.byte_size().get() {
            1 => r as u8 as u64,
            2 => r as u16 as u64,
            4 => r as u32 as u64,
            _ => r,
        }
    }
}

/// sign/zero-extends based on the provided int primitive
fn extend(p: Primitive, x: u64) -> u64 {
    match p {
        Primitive::I1 => x, // TODO: make sure to handle 1-bit ints better
        Primitive::I8 => x as i8 as u64,
        Primitive::U8 => x as u8 as u64,
        Primitive::I16 => x as i16 as u64,
        Primitive::U16 => x as u16 as u64,
        Primitive::I32 => x as i32 as u64,
        Primitive::U32 => x as u32 as u64,
        Primitive::I64 | Primitive::U64 => x,
        Primitive::I128 | Primitive::U128 => todo!("128-bit ints"),
        _ => unreachable!(),
    }
}
