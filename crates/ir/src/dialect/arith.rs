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
        x.wrapping_neg() & mask(p)
    }

    pub fn int_binop(self) -> Option<ArithIntBinOp> {
        Some(match self {
            Self::Int
            | Self::Float
            | Self::Neg
            | Self::Not
            | Self::CastInt
            | Self::CastFloat
            | Self::CastIntToFloat
            | Self::CastFloatToInt => return None,
            Self::Add => ArithIntBinOp::new(|_, a, b| a.wrapping_add(b))
                .commutative()
                .associative()
                .identity(0),
            Self::Sub => ArithIntBinOp::new(|_, a, b| a.wrapping_sub(b)).rhs_identity(0),
            Self::Mul => ArithIntBinOp::new(|_, a, b| a.wrapping_mul(b))
                .commutative()
                .associative()
                .identity(1),
            Self::Div => ArithIntBinOp::new(
                |p, a, b| {
                    if b == 0 {
                        0
                    } else {
                        if p.is_signed_int() {
                            sext(p, a).wrapping_div(sext(p, b)) as u64
                        } else {
                            a.wrapping_div(b)
                        }
                    }
                }
            )
            .rhs_identity(1),
            Self::Rem => ArithIntBinOp::new(
                |p, a, b| {
                    if b == 0 {
                        0
                    } else {
                        if p.is_signed_int() {
                            sext(p, a).wrapping_rem(sext(p, b)) as u64
                        } else {
                            a.wrapping_rem(b)
                        }
                    }
                }
            ),
            Self::Or => ArithIntBinOp::new(|_, a, b| a | b)
                .commutative()
                .associative()
                .identity(0),
            Self::And => ArithIntBinOp::new(|_, a, b| a & b)
                .commutative()
                .identity(u64::MAX),
            Self::Eq => ArithIntBinOp::new(|_, a, b| (a == b) as u64)
                .commutative(),
            Self::NE => ArithIntBinOp::new(|_, a, b| (a != b) as u64)
                .commutative(),
            Self::LT => ArithIntBinOp::new(
                |p, a, b| if p.is_signed_int() {
                    sext(p, a) < sext(p, b)
                } else {
                    a < b
                } as u64,
            ),
            Self::GT => ArithIntBinOp::new(
                |p, a, b| if p.is_signed_int() {
                    sext(p, a) > sext(p, b)
                } else {
                    a > b
                } as u64,
            ),
            Self::LE => ArithIntBinOp::new(
                |p, a, b| if p.is_signed_int() {
                    sext(p, a) <= sext(p, b)
                } else {
                    a <= b
                } as u64,
            ),
            Self::GE => ArithIntBinOp::new(
                |p, a, b| if p.is_signed_int() {
                    sext(p, a) >= sext(p, b)
                } else {
                    a >= b
                } as u64,
            ),
            Arith::Xor => ArithIntBinOp::new(
                |_, a, b| a ^ b
            )
            .commutative()
            .associative()
            .identity(0),
            Arith::Shl => ArithIntBinOp::new(
                |p, a, b| {
                    let w = p.bit_size().get();
                    let b = (b % w) as u32;
                    a << b
                }
            )
            .rhs_identity(0),
            Arith::Shr => ArithIntBinOp::new(|p, a, b| {
                let w = p.bit_size().get();
                let b = (b % w) as u32;
                if p.is_signed_int() {
                    (sext(p, a) >> b) as u64
                } else {
                    a >> b
                }
            })
            .rhs_identity(0),
            Arith::Rol => ArithIntBinOp::new(
                |p, a, b| {
                    let w = p.bit_size().get();
                    let b = (b % w) as u32;
                    if b == 0 {
                        return a;
                    }
                    (a << b) | (a >> (w as u32 - b))
                }
            )
            .rhs_identity(0),
            Arith::Ror => ArithIntBinOp::new(
                |p, a, b| {
                    let w = p.bit_size().get();
                    let b = (b % w) as u32;
                    if b == 0 {
                        return a;
                    }
                    (a >> b) | (a << (w as u32 - b))
                }
            )
            .rhs_identity(0),
        })
    }
}

pub struct ArithIntBinOp {
    fold: fn(Primitive, u64, u64) -> u64,
    pub commutative: bool,
    pub associative: bool,
    pub lhs_identity: Option<u64>,
    pub rhs_identity: Option<u64>,
}
impl ArithIntBinOp {
    fn new(fold: fn(Primitive, u64, u64) -> u64) -> Self {
        Self {
            fold,
            commutative: false,
            associative: false,
            lhs_identity: None,
            rhs_identity: None,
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

    pub fn fold(&self, p: Primitive, a: u64, b: u64) -> u64 {
        let r = (self.fold)(p, a, b);
        r & mask(p)
    }
}

fn sext(p: Primitive, x: u64) -> i64 {
    let s = 64 - p.bit_size().get();
    ((x << s) as i64) >> s
}

fn mask(p: Primitive) -> u64 {
    mask_bits(p.bit_size().get())
}

fn mask_bits(width: u64) -> u64 {
    u64::MAX >> (64 - width)
}
