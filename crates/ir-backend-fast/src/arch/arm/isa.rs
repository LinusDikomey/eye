use std::{fmt, ops};

use ir::{
    Imm, MCReg, Usage,
    mc::{McInst, Register},
};

ir::mc::registers! { RegBits
    GP64 => x0 x1 x2 x3 x4 x5 x6 x7 x8 x9 x10 x11 x12 x13 x14 x15 x16 x17 x18 x19 x20 x21 x22 x23 x24 x25 x26 x27 x28 x29 x30  sp;
    GP32 => w0 w1 w2 w3 w4 w5 w6 w7 w8 w9 w10 w11 w12 w13 w14 w15 w16 w17 w18 w19 w20 w21 w22 w23 w24 w25 w26 w27 w28 w29 w30 wsp;
    FP32 => s0 s1 s2 s3 s4 s5 s6 s7 s8 s9 s10 s11 s12 s13 s14 s15 s16 s17 s18 s19 s20 s21 s22 s23 s24 s25 s26 s27 s28 s29 s30 s31;
    FP64 => d0 d1 d2 d3 d4 d5 d6 d7 d8 d9 d10 d11 d12 d13 d14 d15 d16 d17 d18 d19 d20 d21 d22 d23 d24 d25 d26 d27 d28 d29 d30 d31;
    ZR   => xzr wzr;
    !secondary:
}
impl Reg {
    pub const fn index(self) -> u8 {
        use Reg::*;
        match self {
            x0 | w0 => 0,
            x1 | w1 => 1,
            x2 | w2 => 2,
            x3 | w3 => 3,
            x4 | w4 => 4,
            x5 | w5 => 5,
            x6 | w6 => 6,
            x7 | w7 => 7,
            x8 | w8 => 8,
            x9 | w9 => 9,
            x10 | w10 => 10,
            x11 | w11 => 11,
            x12 | w12 => 12,
            x13 | w13 => 13,
            x14 | w14 => 14,
            x15 | w15 => 15,
            x16 | w16 => 16,
            x17 | w17 => 17,
            x18 | w18 => 18,
            x19 | w19 => 19,
            x20 | w20 => 20,
            x21 | w21 => 21,
            x22 | w22 => 22,
            x23 | w23 => 23,
            x24 | w24 => 24,
            x25 | w25 => 25,
            x26 | w26 => 26,
            x27 | w27 => 27,
            x28 | w28 => 28,
            x29 | w29 => 29,
            x30 | w30 => 30,
            sp | wsp | xzr | wzr => 31,
            s0 | d0 => 32,
            s1 | d1 => 32 + 1,
            s2 | d2 => 32 + 2,
            s3 | d3 => 32 + 3,
            s4 | d4 => 32 + 4,
            s5 | d5 => 32 + 5,
            s6 | d6 => 32 + 6,
            s7 | d7 => 32 + 7,
            s8 | d8 => 32 + 8,
            s9 | d9 => 32 + 9,
            s10 | d10 => 32 + 10,
            s11 | d11 => 32 + 11,
            s12 | d12 => 32 + 12,
            s13 | d13 => 32 + 13,
            s14 | d14 => 32 + 14,
            s15 | d15 => 32 + 15,
            s16 | d16 => 32 + 16,
            s17 | d17 => 32 + 17,
            s18 | d18 => 32 + 18,
            s19 | d19 => 32 + 19,
            s20 | d20 => 32 + 20,
            s21 | d21 => 32 + 21,
            s22 | d22 => 32 + 22,
            s23 | d23 => 32 + 23,
            s24 | d24 => 32 + 24,
            s25 | d25 => 32 + 25,
            s26 | d26 => 32 + 26,
            s27 | d27 => 32 + 27,
            s28 | d28 => 32 + 28,
            s29 | d29 => 32 + 29,
            s30 | d30 => 32 + 30,
            s31 | d31 => 32 + 31,
        }
    }

    pub const fn bit(self) -> RegBits {
        RegBits(1 << self.index() as u64)
    }

    pub const UNIQUE_BITS: [Self; 64] = [
        Self::x0,
        Self::x1,
        Self::x2,
        Self::x3,
        Self::x4,
        Self::x5,
        Self::x6,
        Self::x7,
        Self::x8,
        Self::x9,
        Self::x10,
        Self::x11,
        Self::x12,
        Self::x13,
        Self::x14,
        Self::x15,
        Self::x16,
        Self::x17,
        Self::x18,
        Self::x19,
        Self::x20,
        Self::x21,
        Self::x22,
        Self::x23,
        Self::x24,
        Self::x25,
        Self::x26,
        Self::x27,
        Self::x28,
        Self::x29,
        Self::x30,
        Self::sp,
        Self::d0,
        Self::d1,
        Self::d2,
        Self::d3,
        Self::d4,
        Self::d5,
        Self::d6,
        Self::d7,
        Self::d8,
        Self::d9,
        Self::d10,
        Self::d11,
        Self::d12,
        Self::d13,
        Self::d14,
        Self::d15,
        Self::d16,
        Self::d17,
        Self::d18,
        Self::d19,
        Self::d20,
        Self::d21,
        Self::d22,
        Self::d23,
        Self::d24,
        Self::d25,
        Self::d26,
        Self::d27,
        Self::d28,
        Self::d29,
        Self::d30,
        Self::d31,
    ];
}

pub const TMP_REGISTER: Reg = Reg::x16; // IP0
pub const WZR: MCReg = MCReg::from_inner(Reg::wzr as u32);
pub const XZR: MCReg = MCReg::from_inner(Reg::xzr as u32);
pub const SP: MCReg = MCReg::from_inner(Reg::sp as u32);

#[repr(transparent)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RegBits(u64);
impl RegBits {
    pub fn count_ones(self) -> u32 {
        self.0.count_ones()
    }
}
impl fmt::Display for RegBits {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        self.0.fmt(f)
    }
}
impl ops::Not for RegBits {
    type Output = Self;

    fn not(self) -> Self::Output {
        Self(!self.0)
    }
}
impl ops::BitAnd for RegBits {
    type Output = Self;

    fn bitand(self, rhs: Self) -> Self::Output {
        Self(self.0 & rhs.0)
    }
}
impl ops::BitOr for RegBits {
    type Output = Self;

    fn bitor(self, rhs: Self) -> Self::Output {
        Self(self.0 | rhs.0)
    }
}
impl RegBits {
    pub const fn new() -> Self {
        Self(0)
    }

    const fn all() -> Self {
        Self(u64::MAX)
    }

    fn get(&self, r: Reg) -> bool {
        self.0 & r.bit().0 != 0
    }

    fn set(&mut self, r: Reg, set: bool) {
        let bit = r.bit();
        if set {
            self.0 |= bit.0;
        } else {
            self.0 &= !bit.0;
        }
    }
}

const U12: Imm = Imm::new(12, false, 1);
const U13A2: Imm = Imm::new(13, false, 2);
const U14A4: Imm = Imm::new(14, false, 4);
const U15A8: Imm = Imm::new(15, false, 8);

const I9A4: Imm = Imm::new(9, true, 4);
const I10A8: Imm = Imm::new(10, true, 8);

ir::instructions! {
    Arm "arm" ArmInsts

    !all_return unit

    orr_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;
    > mov_32 _, WZR, _, 0u32;
    orr_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;
    > mov_64 _, WZR, _, 0u32;

    and_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;
    and_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;

    /// imms + 1 ones, rotated right by immr or repeated values for imms > 31
    and_i32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    /// imms + 1 ones, rotated right by immr or repeated values for imms > 63
    /// (currently not possible since N=1 is fixed for now)
    and_i64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;

    eor_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;
    eor_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) shift_amount: Int32;

    // shift = hw * 16
    movz_32 dst: MCReg(Usage::Def) hw: Int32 imm16: Int32;
    > mov_32 _, 0u32, _; // TODO: alias should also apply when both hw and imm16 are nonzero
    movz_64 dst: MCReg(Usage::Def) hw: Int32 imm16: Int32;
    > mov_64 _, 0u32, _; // TODO: alias should also apply when both hw and imm16 are nonzero
    movk_32 dst: MCReg(Usage::DefUse) hw: Int32 imm16: Int32;
    movk_64 dst: MCReg(Usage::DefUse) hw: Int32 imm16: Int32;

    ldrb_32 dst: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, U12);
    ldrh_32 dst: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, U13A2);
    ldr_32  dst: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, U14A4);
    ldr_64  dst: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, U15A8);

    strb_32 src: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, U12);
    strh_32 src: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, U13A2);
    str_32  src: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, U14A4);
    str_64  src: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, U15A8);

    ldp_32 dst1: MCReg(Usage::Def) dst2: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, I9A4);
    ldp_64 dst1: MCReg(Usage::Def) dst2: MCReg(Usage::Def) addr: MCRegOffset(Usage::Use, I10A8);

    stp_32 src1: MCReg(Usage::Use) src2: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, I9A4);
    stp_64 src1: MCReg(Usage::Use) src2: MCReg(Usage::Use) addr: MCRegOffset(Usage::Use, I10A8);

    ret_0   target: MCReg(Usage::Use);
    ret_64  target: MCReg(Usage::Use);
    ret1_28 target: MCReg(Usage::Use);

    // TODO: alias for the various bfm instructions
    sbfm_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    > sxtb_32 _, _, 0u32, 7u32;
    > sxth_32 _, _, 0u32, 15u32;
    sbfm_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    > sxtb_64 _, _, 0u32, 7u32;
    > sxth_64 _, _, 0u32, 15u32;
    > sxtw_64 _, _, 0u32, 31u32;

    bfm_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    bfm_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;

    ubfm_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    > uxtb_32 _, _, 0u32, 7u32;
    > uxth_32 _, _, 0u32, 15u32;
    ubfm_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) immr6: Int32 imms6: Int32;
    > uxtb_64 _, _, 0u32, 7u32;
    > uxth_64 _, _, 0u32, 15u32;
    > uxtw_64 _, _, 0u32, 31u32;

    add_i32 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;
    add_i64 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;

    add_regoffset64 dst: MCReg(Usage::Def) ro: MCRegOffset(Usage::Use, U12);

    add_r32 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) b: MCReg(Usage::Use);
    add_r64 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) b: MCReg(Usage::Use);

    sub_i32 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;
    sub_i64 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;

    sub_r32 rd: MCReg(Usage::Def) rm: MCReg(Usage::Use) rn: MCReg(Usage::Use);
    > neg_r32 _, WZR, _;
    sub_r64 rd: MCReg(Usage::Def) rm: MCReg(Usage::Use) rn: MCReg(Usage::Use);
    > neg_r64 _, XZR, _;

    sub_e32 rd: MCReg(Usage::Def) rm: MCReg(Usage::Use) rn: MCReg(Usage::Use);
    sub_e64 rd: MCReg(Usage::Def) rm: MCReg(Usage::Use) rn: MCReg(Usage::Use);

    subs_i32 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;
    > cmp_i32 WZR, _, _;
    subs_i64 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) imm12: Int32;
    > cmp_i64 XZR, _, _;

    subs_r32 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) b: MCReg(Usage::Use);
    > cmp_r32  WZR, _, _;
    subs_r64 dst: MCReg(Usage::Def) a: MCReg(Usage::Use) b: MCReg(Usage::Use);
    > cmp_r64  XZR, _, _;

    madd_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) a: MCReg(Usage::Use);
    > mul_32 _, _, _, WZR;

    madd_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) a: MCReg(Usage::Use);
    > mul_64 _, _, _, XZR;

    // FIXME: correct names
    msub_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) a: MCReg(Usage::Use);
    msub_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use) a: MCReg(Usage::Use);

    sdiv_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    sdiv_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    udiv_32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    udiv_64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    /// technically called lslv/lsrv but the lsl/lsr aliases always apply
    lsl_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    lsl_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    lsr_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    lsr_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    asr_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    asr_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    ror_r32 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);
    ror_r64 rd: MCReg(Usage::Def) rn: MCReg(Usage::Use) rm: MCReg(Usage::Use);

    csinc_32 dst: MCReg(Usage::Def) n: MCReg(Usage::Use) m: MCReg(Usage::Use) cond: Int32;
    > cset_32 _, WZR, WZR, _;
    csinc_64 dst: MCReg(Usage::Def) n: MCReg(Usage::Use) m: MCReg(Usage::Use) cond: Int32;
    > cset_64 _, XZR, XZR, _;

    b block: BlockId;
    bcond block: BlockId cond: Int32;
    bl_function function: FunctionId;
    blr rn: MCReg(Usage::Use);


    // pseudoinstructions for loading a function/global address via (ldrp)+ldr
    function_addr dst: MCReg(Usage::Def) function: FunctionId;
    global_addr dst: MCReg(Usage::Def) global: GlobalId;
}

impl McInst for Arm {
    type Reg = Reg;

    fn implicit_def(
        &self,
        abi: &'static dyn ir::mc::Abi<Self>,
    ) -> <Self::Reg as ir::mc::Register>::RegisterBits {
        match self {
            Self::bl_function | Self::blr => abi.caller_saved(),
            _ => Reg::NO_BITS,
        }
    }

    fn implicit_use(
        &self,
        _abi: &'static dyn ir::mc::Abi<Self>,
    ) -> <Self::Reg as ir::mc::Register>::RegisterBits {
        Reg::NO_BITS
    }
}
impl Arm {
    pub fn is_ret(&self) -> bool {
        matches!(self, Self::ret_0 | Self::ret_64 | Self::ret1_28)
    }

    pub fn is_call(&self) -> bool {
        matches!(self, Self::bl_function | Self::blr)
    }
}

#[allow(unused)]
pub enum Cond {
    /// ==
    EQ,
    /// !=
    NE,
    /// unsigned >=
    CS,
    /// unsigned <
    CC,
    /// negative
    MI,
    /// positive or zero
    PL,
    /// overflow
    VS,
    /// no overflow
    VC,
    /// unsigned >
    HI,
    /// unsigned <=
    LS,
    /// signed >=
    GE,
    /// signed <
    LT,
    /// signed >
    GT,
    /// signed <=
    LE,
    /// always
    AL,
    /// also evaluates to always but shouldn't be used
    #[deprecated = "historically 'never', shouldn't be used anymore"]
    NV,
}
