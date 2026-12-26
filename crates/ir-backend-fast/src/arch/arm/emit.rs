use ir::{BlockId, FunctionId, GlobalId, Imm, parameter_types::Int32};

use crate::arch::arm::isa::{Arm, Reg, RegClass, RegOffset};

type Emitter<'a> = crate::emit::Emitter<'a, Reg>;

impl crate::Emit for Arm {
    const TMP: Self::Reg = super::isa::TMP_REGISTER;

    fn implement_copy(text: &mut Vec<u8>, to: Self::Reg, from: Self::Reg) {
        let checked_reg = if to == super::isa::TMP_REGISTER {
            from
        } else {
            to
        };
        let (fp, sf) = match checked_reg.class() {
            RegClass::GP32 => (false, false),
            RegClass::GP64 => (false, true),
            RegClass::FP32 => (true, false),
            RegClass::FP64 => (true, true),
            RegClass::ZR => unreachable!("shouldn't emit copy with ZR"),
        };
        if fp {
            text.extend(fmov_reg((to, from), sf).to_le_bytes());
        } else {
            let zr = if sf { Reg::xzr } else { Reg::wzr };
            text.extend(orr(sf, (to, zr, from, 0)).to_le_bytes());
        }
    }

    fn implement_stack_addr(_text: &mut Vec<u8>, _to: Self::Reg, _slot: ir::StackSlot) {
        todo!()
    }

    fn emit(e: &mut Emitter, inst: ir::TypedInstruction<Self>) {
        use Arm as I;
        let op = inst.op();
        let op: u32 = match op {
            I::and_r32 | I::and_r64 => {
                logical_shifted_reg(op == I::and_r64, 0b00, false, e.ir.typed_args(&inst))
            }
            I::and_i32 | I::and_i64 => logical_imm(op == I::and_i64, 0b00, e.ir.typed_args(&inst)),
            I::orr_32 | I::orr_64 => orr(op == I::orr_64, e.ir.typed_args(&inst)),
            I::eor_r32 | I::eor_r64 => {
                logical_shifted_reg(op == I::eor_r64, 0b10, false, e.ir.typed_args(&inst))
            }
            I::movz_32 | I::movz_64 => mov_imm(0b10, e.ir.typed_args(&inst), op == I::movz_64),
            I::movk_32 | I::movk_64 => mov_imm(0b11, e.ir.typed_args(&inst), op == I::movk_64),
            I::ldrb_32
            | I::ldrh_32
            | I::ldr_32
            | I::ldr_64
            | I::strb_32
            | I::strh_32
            | I::str_32
            | I::str_64 => {
                let is_load = matches!(op, I::ldrb_32 | I::ldrh_32 | I::ldr_32 | I::ldr_64);
                let (dst, mem): (Reg, RegOffset) = e.ir.typed_args(&inst);
                let mut offset = mem.1;
                let size = match op {
                    I::ldrb_32 | I::strb_32 => Size::S1,
                    I::ldrh_32 | I::strh_32 => {
                        offset >>= 1;
                        Size::S2
                    }
                    I::ldr_32 | I::str_32 => {
                        offset >>= 2;
                        Size::S4
                    }
                    I::ldr_64 | I::str_64 => {
                        offset >>= 3;
                        Size::S8
                    }
                    _ => unreachable!(),
                };
                if mem.1 > (1 << 12) {
                    panic!("ldr offset too large");
                }
                load_store_unsigned_imm(is_load, size, offset as u16, mem.0, dst)
            }
            I::ldp_32 | I::ldp_64 | I::stp_32 | I::stp_64 => {
                let is_load = matches!(op, I::ldp_32 | I::ldp_64);
                let is_64 = matches!(op, I::ldp_64 | I::stp_64);
                let (dst1, dst2, mem): (Reg, Reg, RegOffset) = e.ir.typed_args(&inst);
                let imm = if is_64 {
                    Imm::new(10, true, 8)
                } else {
                    Imm::new(9, true, 8)
                };
                load_store_pair_signed_imm(
                    if is_64 { 0b10 } else { 0b00 },
                    is_load,
                    imm.encode(mem.1).unwrap(),
                    dst2,
                    mem.0,
                    dst1,
                )
            }
            I::ret_0 | I::ret_64 | I::ret1_28 => ret(e.ir.typed_args(&inst)),
            I::sbfm_32 | I::sbfm_64 => bfm(op == I::sbfm_64, 0b00, e.ir.typed_args(&inst)),
            I::bfm_32 | I::bfm_64 => bfm(op == I::bfm_64, 0b01, e.ir.typed_args(&inst)),
            I::ubfm_32 | I::ubfm_64 => bfm(op == I::ubfm_64, 0b10, e.ir.typed_args(&inst)),
            I::add_i32 | I::add_i64 => add_sub_imm(
                op == I::add_i64,
                false,
                false,
                false,
                e.ir.typed_args(&inst),
            ),
            I::add_regoffset64 => {
                let (dst, ro): (Reg, RegOffset) = e.ir.typed_args(&inst);
                add_sub_imm(true, false, false, false, (dst, ro.0, ro.1 as u32))
            }
            I::add_r32 | I::add_r64 => {
                add_sub_shifted(op == I::add_r64, false, false, e.ir.typed_args(&inst))
            }
            I::sub_i32 | I::sub_i64 => {
                add_sub_imm(op == I::sub_i64, true, false, false, e.ir.typed_args(&inst))
            }
            I::sub_r32 | I::sub_r64 => {
                add_sub_shifted(op == I::sub_r64, true, false, e.ir.typed_args(&inst))
            }
            I::sub_e32 | I::sub_e64 => {
                add_sub_extended(op == I::sub_e64, true, false, e.ir.typed_args(&inst))
            }
            I::subs_i32 | I::subs_i64 => {
                add_sub_imm(op == I::subs_i64, true, true, false, e.ir.typed_args(&inst))
            }
            I::subs_r32 | I::subs_r64 => {
                add_sub_shifted(op == I::subs_r64, true, true, e.ir.typed_args(&inst))
            }
            I::madd_32 | I::madd_64 => madd_sub(op == I::madd_64, false, e.ir.typed_args(&inst)),
            I::msub_32 | I::msub_64 => madd_sub(op == I::msub_64, true, e.ir.typed_args(&inst)),
            I::sdiv_32 | I::sdiv_64 | I::udiv_32 | I::udiv_64 => div(
                matches!(op, I::sdiv_64 | I::udiv_64),
                matches!(op, I::sdiv_32 | I::sdiv_64),
                e.ir.typed_args(&inst),
            ),
            I::lsl_r32 | I::lsl_r64 => shift(op == I::lsl_r64, 0b00, e.ir.typed_args(&inst)),
            I::lsr_r32 | I::lsr_r64 => shift(op == I::lsr_r64, 0b01, e.ir.typed_args(&inst)),
            I::asr_r32 | I::asr_r64 => shift(op == I::asr_r64, 0b10, e.ir.typed_args(&inst)),
            I::ror_r32 | I::ror_r64 => shift(op == I::ror_r64, 0b11, e.ir.typed_args(&inst)),
            I::csinc_32 | I::csinc_64 => csinc(op == I::csinc_64, e.ir.typed_args(&inst)),
            I::b | I::bcond => {
                let (target, cond) = match op {
                    I::b => (e.ir.typed_args(&inst), None),
                    I::bcond => {
                        let (target, cond): (BlockId, u32) = e.ir.typed_args(&inst);
                        (target, Some(cond))
                    }
                    _ => unreachable!(),
                };
                let my_offset = e.offset_in_function();
                if cond.is_none() && e.is_next(target) {
                    return;
                }
                let offset = if let Some(known_target) = e.block_offset(target) {
                    known_target.checked_signed_diff(my_offset).unwrap()
                } else {
                    e.missing_block_addrs
                        .push((my_offset, target, cond.is_some()));
                    0
                };
                if let Some(cond) = cond {
                    branch_cond(offset, cond as u8)
                } else {
                    branch(false, offset)
                }
            }
            I::bl_function => {
                let function: FunctionId = e.ir.typed_args(&inst);
                e.relocations.push(crate::Relocation::FunctionCall(
                    function.function,
                    e.text.len() as u64,
                ));
                branch(true, 0)
            }
            I::blr => blr(e.ir.typed_args(&inst)),
            I::function_addr => {
                let (dst, function): (Reg, FunctionId) = e.ir.typed_args(&inst);
                let offset = e.text.len() as u64;
                e.text.extend(adrp(dst, 0).to_le_bytes());
                e.relocations
                    .push(crate::Relocation::FunctionAddr(function.function, offset));
                add_sub_imm(true, false, false, false, (dst, dst, 0))
            }
            I::global_addr => {
                let (dst, global): (Reg, GlobalId) = e.ir.typed_args(&inst);
                let offset = e.text.len() as u64;
                e.text.extend(adrp(dst, 0).to_le_bytes());
                e.relocations
                    .push(crate::Relocation::GlobalAddr(global.idx, offset));
                load_store_unsigned_imm(true, Size::S8, 0, dst, dst)
            }
        };
        e.text.extend(op.to_le_bytes());
    }

    fn replace_missing_block_addr(
        text_from_offset: &mut [u8],
        is_conditional: bool,
        target_offset: i32,
    ) {
        let inst = u32::from_le_bytes(text_from_offset[..4].try_into().unwrap());
        let inst = if is_conditional {
            inst | BRANCH_COND_TARGET.encode(target_offset).unwrap() << BRANCH_COND_SHIFT
        } else {
            inst | BRANCH_TARGET.encode(target_offset).unwrap()
        };
        text_from_offset[..4].copy_from_slice(&inst.to_le_bytes());
    }
}

macro_rules! assert_num_equal {
    ($a: expr, $b: expr) => {
        let _: [(); $a] = [(); $b];
    };
}

const fn correct_length_binary_literal(s: &str, len: usize) -> bool {
    let b = s.as_bytes();
    b.len() >= 2 && b[0] == b'0' && b[1] == b'b' && b.len() - 2 == len
}
macro_rules! encode {
    (@parse $prev_bit: literal) => { 0u32 };
    (@parse $prev_bit: literal $hi: literal .. $lo: literal $lit: literal, $($rest: tt)*) => {
        ({
            assert_num_equal!($prev_bit, $hi+ 1);
            const _: () = assert!(correct_length_binary_literal(
                stringify!($lit),
                $hi - $lo + 1
            ));
            $lit << $lo
        }) | encode!(@parse $lo $($rest)*)
    };
    (@parse $prev_bit: literal $hi: literal .. $lo: literal $value: expr, $($rest: tt)*) => {
        ({
            assert_num_equal!($prev_bit, $hi+ 1);
            let value = u32::from($value);
            let width = $hi - $lo + 1;
            debug_assert!(width == 32 || value < (1 << width));
            value << $lo
        }) | encode!(@parse $lo $($rest)*)
    };
    (@parse $prev_bit: literal $bit: literal $value: expr, $($rest: tt)*) => {
        ({
            let v: bool = $value;
            assert_num_equal!($prev_bit, $bit + 1);
            u32::from(v) << $bit
        }) | encode!(@parse $bit $($rest)*)
    };
    (@parse $($invalid:tt)*) => {
        compile_error!("invalid bitfield syntax")
    };
    ($($rest: tt)*) => { encode!(@parse 32 $($rest)*) };
}

const BRANCH_TARGET: Imm = Imm::new(28, true, 4);
const BRANCH_COND_TARGET: Imm = Imm::new(21, true, 4);
const BRANCH_COND_SHIFT: u32 = 5;

fn branch(link: bool, offset: i32) -> u32 {
    let offset26 = BRANCH_TARGET.encode(offset).unwrap();
    encode! {
        31 link,
        30..26 0b00101,
        25..0 offset26,
    }
}

fn branch_cond(offset: i32, cond: u8) -> u32 {
    let offset19 = BRANCH_COND_TARGET.encode(offset).unwrap();
    encode! {
        31..24 0b01010100,
        23..5 offset19,
        4 false,
        3..0 cond,
    }
}

fn blr(rn: Reg) -> u32 {
    encode! {
        31..10 0b1101011000111111000000,
        9..5 rn.index(),
        4..0 0b00000,
    }
}

fn orr(sf: bool, args: (Reg, Reg, Reg, u32)) -> u32 {
    logical_shifted_reg(sf, 0b01, false, args)
}

fn fmov_reg((rd, rn): (Reg, Reg), sf: bool) -> u32 {
    ((sf as u32) << 22)
        | (0b11110 << 24)
        | (0b100000 << 10)
        | ((rn.index() as u32) << 5)
        | rd.index() as u32
}

fn logical_shifted_reg(
    sf: bool,
    opc: u8,
    n: bool,
    (rd, rn, rm, imm6): (Reg, Reg, Reg, u32),
) -> u32 {
    encode! {
        31     sf,
        30..29 opc,
        28..24 0b01010,
        23..22 0b00, // shift = lsl
        21     n,
        20..16 rm.index(),
        15..10 imm6,
         9.. 5 rn.index(),
         4.. 0 rd.index(),
    }
}

fn logical_imm(sf: bool, op: u8, (rd, rn, immr6, imms6): (Reg, Reg, Int32, Int32)) -> u32 {
    encode! {
        31 sf,
        30..29 op,
        28..23 0b100100,
        22 sf, // N, currently fixed to sf
        21..16 immr6,
        15..10 imms6,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

#[repr(u8)]
enum Size {
    S1 = 0b00,
    S2 = 0b01,
    S4 = 0b10,
    S8 = 0b11,
}

fn load_store_unsigned_imm(load: bool, size: Size, imm12: u16, rn: Reg, rt: Reg) -> u32 {
    encode! {
        31..30 size as u32,
        29..24 0b111001,
        23     false,
        22     load,
        21..10 imm12,
        9..5 rn.index(),
        4..0 rt.index(),
    }
}

fn load_store_pair_signed_imm(opc: u8, load: bool, imm7: u32, rt2: Reg, rn: Reg, rt: Reg) -> u32 {
    encode! {
        31..30 opc,
        29..23 0b1010010,
        22     load,
        21..15 imm7,
        14..10 rt2.index(),
        9 .. 5 rn.index(),
        4 .. 0 rt.index(),
    }
}

fn mov_imm(opc: u8, (rd, hw, imm16): (Reg, Int32, Int32), sf: bool) -> u32 {
    encode! {
        31     sf,
        30..29 opc,
        28..23 0b100101,
        22..21 hw,
        20..5  imm16,
         4..0  rd.index(),
    }
}

fn ret(rn: Reg) -> u32 {
    encode! {
        31..10 0b1101011001011111000000,
         9..5  rn.index(),
         4..0 0b00000,
    }
}

fn bfm(sf: bool, op: u32, (rd, rn, immr6, imms6): (Reg, Reg, u32, u32)) -> u32 {
    encode! {
        31 sf,
        30..29 op,
        28..23 0b100110,
        22 sf,
        21..16 immr6,
        15..10 imms6,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn add_sub_imm(
    sf: bool,
    sub: bool,
    set_flags: bool,
    shift: bool,
    (rd, rn, imm12): (Reg, Reg, u32),
) -> u32 {
    debug_assert!(imm12 < (1 << 12));

    encode! {
        31 sf,
        30 sub,
        29 set_flags,
        28..23 0b100010,
        22 shift,
        21..10 imm12,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn add_sub_extended(sf: bool, sub: bool, set_flags: bool, (rd, rn, rm): (Reg, Reg, Reg)) -> u32 {
    encode! {
        31 sf,
        30 sub,
        29 set_flags,
        28..24 0b01011,
        23..22 0b00, // opt
        21 true,
        20..16 rm.index(),
        15..13 0b010, // option
        12..10 0b000, // imm3
        9..5 rn.index(),
        4..0 rd.index(),

    }
}

fn add_sub_shifted(sf: bool, sub: bool, set_flags: bool, (rd, rn, rm): (Reg, Reg, Reg)) -> u32 {
    encode! {
        31 sf,
        30 sub,
        29 set_flags,
        28..24 0b01011,
        23..22 0b00, // shift
        21 false,
        20..16 rm.index(),
        15..10 0b000000, // imm6
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn adrp(rd: Reg, imm: u32) -> u32 {
    encode! {
        31 true,
        30..29 imm & 0b11,
        28..24 0b10000,
        23..5 imm >> 2,
        4..0 rd.index(),
    }
}

fn madd_sub(sf: bool, sub: bool, (rd, rn, rm, ra): (Reg, Reg, Reg, Reg)) -> u32 {
    encode! {
        31 sf,
        30..21 0b0011011000,
        20..16 rm.index(),
        15 sub,
        14..10 ra.index(),
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn div(sf: bool, signed: bool, (rd, rn, rm): (Reg, Reg, Reg)) -> u32 {
    encode! {
        31 sf,
        30..21 0b0011010110,
        20..16 rm.index(),
        15..11 0b00001,
        10 signed,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn shift(sf: bool, op2: u32, (rd, rn, rm): (Reg, Reg, Reg)) -> u32 {
    encode! {
        31 sf,
        30..21 0b0011010110,
        20..16 rm.index(),
        15..12 0b0010,
        11..10 op2,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}

fn csinc(sf: bool, (rd, rn, rm, cond): (Reg, Reg, Reg, u32)) -> u32 {
    encode! {
        31 sf,
        30..21 0b0011010100,
        20..16 rm.index(),
        15..12 cond ^ 0b0001,
        11..10 0b01,
        9..5 rn.index(),
        4..0 rd.index(),
    }
}
