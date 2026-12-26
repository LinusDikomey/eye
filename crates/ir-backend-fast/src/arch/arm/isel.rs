use std::convert::Infallible;

use ir::{
    BlockGraph, BlockId, Environment, FunctionId, IntoArgs, MCReg, MCRegOffset, ModuleOf,
    Primitive, Ref, StackSlot, Type, TypeId, Types,
    mc::{BackendState, Mc, parallel_copy},
    modify::{Insert, IrModify},
    rewrite::{ReverseRewriteOrder, Rewrite},
    slots::Slots,
};

use crate::{
    ArithClass, IselCtx, Size,
    arch::{
        arm::isa::{Arm, Cond, Reg, RegClass, WZR, XZR},
        prepare_isel,
    },
    arith_class, int_size_of_ref,
};

impl crate::InstructionSelector<Arm> for InstructionSelector {
    fn codegen(
        &self,
        env: &ir::Environment,
        body: &ir::FunctionIr,
        types: &ir::Types,
        main_module: ir::ModuleId,
        abi: &'static dyn ir::mc::Abi<Arm>,
        target: &target::Target,
        state: &mut BackendState,
    ) -> ir::FunctionIr {
        let body = body.clone();
        let block_graph = BlockGraph::calculate(&body, env);
        let mut regs = Slots::with_default(&body, types, MCReg::from_virt(0));
        let mut ir = IrModify::new(body);
        prepare_isel::<Reg>(
            env,
            &block_graph,
            &mut regs,
            &mut ir,
            types,
            state,
            self.mem,
            self.mc,
            self.tuple,
            reg_class_of_primitive,
        );

        let args = ir.get_block_args(BlockId::ENTRY);
        abi.implement_params(args, &mut ir, env, self.mc, self.arm, types, &regs, state);

        let mut ctx = IselCtx::new(
            main_module,
            env,
            &ir,
            regs,
            self.mc,
            abi,
            target,
            state,
            &block_graph,
            self.arm,
        );

        ir::rewrite::rewrite_in_place(
            &mut ir,
            types,
            env,
            &mut ctx,
            self,
            ReverseRewriteOrder::new(&block_graph),
        );
        ir.finish_and_compress(env)
    }
}

fn reg_class_of_primitive(p: Primitive) -> RegClass {
    use Primitive as P;
    match p {
        P::I1 | P::I8 | P::U8 | P::I16 | P::U16 | P::I32 | P::U32 => RegClass::GP32,
        P::I64 | P::U64 | P::Ptr => RegClass::GP64,
        P::F32 | P::F64 => todo!("floats"),
        P::I128 | P::U128 => todo!("large ints"),
    }
}

ir::visitor! {
    InstructionSelector,
    Rewrite,
    ir, types, inst, block, env, dialects,
    ctx: IselCtx<'_, Arm>;

    use builtin: ir::Builtin;
    use arith: ir::dialect::Arith;
    use cf: ir::dialect::Cf;
    use mem: ir::dialect::Mem;
    use tuple: ir::dialect::Tuple;

    use arm: Arm;
    use mc: ir::mc::Mc;

    patterns:
    (builtin.Undef) => {
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = arith.Int (#x)) => {
        match int_size_of_ref(r, ir, types) {
            Size::S8 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, arm.movz_32(reg, 0, x as u8 as u32));
            }
            Size::S16 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, arm.movz_32(reg, 0, x as u16 as u32));
            }
            size @ (Size::S32 | Size::S64) => {
                let reg = ctx.regs.get_one(r);
                let hws = if size == Size::S64 { 4 } else { 2 };
                let value = x;
                let mut first = true;
                for hw in 0..hws {
                    let imm = (value >> (16 * hw)) as u16;
                    if imm == 0 && value != 0 { continue }
                    match (first, size) {
                        (true, Size::S64) => ir.replace(env, r, arm.movz_64(reg, hw, imm.into())),
                        (true, _) => ir.replace(env, r, arm.movz_32(reg, hw, imm.into())),
                        (false, Size::S64) => {
                            ir.add_after(env, r, arm.movk_64(reg, hw, imm.into()));
                        }
                        (false, _) => {
                            ir.add_after(env, r, arm.movk_32(reg, hw, imm.into()));
                        }
                    }
                    if value == 0 {
                        break;
                    }
                    first = false;
                }
            }
            Size::S128 => todo!("128 bit ints")
        }
    };
    (%r = arith.Neg a) => {
        let p: Primitive = types[ir.get_ref_ty(r)].primitive().unwrap();
        if p.byte_size().get() == 8 {
            ir.replace(env, r, arm.sub_r64(ctx.regs.get_one(r), XZR, ctx.regs.get_one(a)));
        } else {
            ir.replace(env, r, arm.sub_r32(ctx.regs.get_one(r), WZR, ctx.regs.get_one(a)));
        }
    };
    (%r = arith.Not a) => {
        let res = ctx.regs.get_one(r);
        if let Some(b) = a.into_bool() {
            ir.replace(env, r, arm.movz_32(res, 0, (!b) as u8 as u32));
        } else {
            ir.add_before(env, r, arm.subs_i32(WZR, ctx.regs.get_one(a), 1));
            ir.replace(env, r, arm.csinc_32(res, WZR, WZR, Cond::NE as u32));
        }
    };
    (%r = arith.Add a b) => ctx.arith(
        env, ir, types, r, a, b,
        Ext::Any,
        |r, a, b| arm.add_r32(r, a, b),
        |r, a, b| arm.add_r64(r, a, b),
    );
    (%r = arith.Sub a b) => ctx.arith(
        env, ir, types, r, a, b,
        Ext::Any,
        |r, a, b| arm.sub_r32(r, a, b),
        |r, a, b| arm.sub_r64(r, a, b),
    );
    (%r = arith.Mul a b) => ctx.arith(
        env, ir, types, r, a, b,
        Ext::Any,
        |r, a, b| arm.madd_32(r, a, b, WZR),
        |r, a, b| arm.madd_64(r, a, b, XZR),
    );
    (%r = arith.Div a b) => {
        // TODO: different integer widths
        let p: Primitive = types[ir.get_ref_ty(r)].primitive().unwrap();
        let a = use_val(env, ir, types, &ctx.regs, arm, r, a, Ext::Natural);
        let b = use_val(env, ir, types, &ctx.regs, arm, r, b, Ext::Natural);
        let dst = ctx.regs.get_one(r);
        ctx.perform_div(env, ir, p, r, dst, a, b)
    };
    (%r = arith.Rem a b) => {
        let p: Primitive = types[ir.get_ref_ty(r)].primitive().unwrap();
        let a = use_val(env, ir, types, &ctx.regs, arm, r, a, Ext::Natural);
        let b = use_val(env, ir, types, &ctx.regs, arm, r, b, Ext::Natural);
        let dst = ctx.regs.get_one(r);
        ctx.perform_div(env, ir, p, r, dst, a, b);
        if p.byte_size().get() == 8 {
            ir.add_after(env, r, arm.msub_64(dst, dst, b, a));
        } else {
            ir.add_after(env, r, arm.msub_32(dst, dst, b, a));
        }
    };

    (%r = arith.Or a b) => ctx.arith(
        env, ir, types, r, a, b, Ext::Any,
        |r, a, b| arm.orr_32(r, a, b, 0),
        |r, a, b| arm.orr_64(r, a, b, 0),
    );
    (%r = arith.And a b) => ctx.arith(
        env, ir, types, r, a, b, Ext::Any,
        |r, a, b| arm.and_r32(r, a, b, 0),
        |r, a, b| arm.and_r64(r, a, b, 0),
    );

    (%r = arith.Eq a b) => ctx.cond(env, ir, types, r, a, b, Cond::EQ, Cond::EQ);
    (%r = arith.NE a b) => ctx.cond(env, ir, types, r, a, b, Cond::NE, Cond::NE);
    (%r = arith.LT a b) => ctx.cond(env, ir, types, r, a, b, Cond::LT, Cond::CC);
    (%r = arith.GT a b) => ctx.cond(env, ir, types, r, a, b, Cond::GT, Cond::HI);
    (%r = arith.LE a b) => ctx.cond(env, ir, types, r, a, b, Cond::LE, Cond::LS);
    (%r = arith.GE a b) => ctx.cond(env, ir, types, r, a, b, Cond::GE, Cond::CS);

    (%r = arith.Xor a b) => ctx.arith(
        env, ir, types, r, a, b, Ext::Any,
        |r, a, b| arm.eor_r32(r, a, b, 0),
        |r, a, b| arm.eor_r64(r, a, b, 0),
    );
    (%r = arith.Shl a b) => ctx.arith(
        env, ir, types, r, a, b, Ext::Any,
        |r, a, b| arm.lsl_r32(r, a, b),
        |r, a, b| arm.lsl_r64(r, a, b),
    );
    (%r = arith.Shr a b) => {
        if types[ir.get_ref_ty(r)].primitive::<Primitive>().unwrap().is_signed_int() {
            ctx.arith(
                env, ir, types, r, a, b, Ext::Natural,
                |r, a, b| arm.asr_r32(r, a, b),
                |r, a, b| arm.asr_r64(r, a, b),
            );
        } else {
            ctx.arith(
                env, ir, types, r, a, b, Ext::Natural,
                |r, a, b| arm.lsr_r32(r, a, b),
                |r, a, b| arm.lsr_r64(r, a, b),
            );
        }
    };
    (%r = arith.Rol a b) => ctx.rotate(env, ir, types, true, r, a, b);
    (%r = arith.Ror a b) => ctx.rotate(env, ir, types, false, r, a, b);

    (%r = arith.CastInt x) => {
        let src = ctx.regs.get_one(x);
        let dst = ctx.regs.get_one(r);
        ctx.int_cast(env, ir, r, src, dst, arith_class(x, ir, types), arith_class(r, ir, types));
    };
    (%r = arith.CastFloat a) => todo!("floats");
    (%r = arith.CastIntToFloat a) => todo!("floats");
    (%r = arith.CastFloatToInt a) => todo!("floats");

    (%r = tuple.MemberValue _ _) => Rewrite::Rename(Ref::UNIT);
    (%r = tuple.InsertMember _ _ _) => Rewrite::Rename(Ref::UNIT);

    (%r = mc.StackValue _ (#slot)) => {
        let out = ctx.regs.get_one(r);
        arm.add_regoffset64(out, MCRegOffset(StackSlot::new(slot as u32).into(), 0))
    };
    (%r = mem.Load ptr) => {
        ctx.load_store(ir, env, types, Insert::Before(r), true, arm, r, ptr);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.Store ptr value) => {
        ctx.load_store(ir, env, types, Insert::Before(r), false, arm, value, ptr);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.MemberPtr ptr (type tuple_ty) (#idx)) => {
        let Type::Tuple(elem_types) = types[tuple_ty] else {
            unreachable!()
        };
        let offset = ir::offset_in_tuple(elem_types, idx as u32, types, env.primitives());
        ctx.ptr_offset(ir, types, env, r, ptr, offset);
    };
    (%r = mem.IntToPtr x) => ctx.int_cast(
        env,
        ir,
        r,
        ctx.regs.get_one(x),
        ctx.regs.get_one(r),
        arith_class(x, ir, types),
        (ArithClass::Unsigned, Size::S64),
    );
    (%r = mem.PtrToInt x) => ctx.int_cast(
        env,
        ir,
        r,
        ctx.regs.get_one(x),
        ctx.regs.get_one(r),
        (ArithClass::Unsigned, Size::S64),
        arith_class(r, ir, types),
    );
    (%r = mem.Global (global id)) => arm.global_addr(ctx.regs.get_one(r), id);
    (%r = mem.ArrayIndex array_ptr (type elem_ty) idx) => {
        // TODO(codegen): use common index math abstractions utilizing shifts etc
        let ptr = ctx.regs.get_one(array_ptr);
        let idx = ctx.regs.get_one(idx);
        let dst = ctx.regs.get_one(r);
        let tmp_stride = ir.new_reg::<Reg>(RegClass::GP64);
        let stride = ir::type_layout(types[elem_ty], types, env.primitives()).stride();
        if stride >= 1 << 16 {
            todo!("large array stride")
        }
        ir.add_before(env, r, arm.movz_64(tmp_stride, 0, stride as u32));
        arm.madd_64(dst, idx, tmp_stride, ptr)
    };
    (%r = mem.Offset ptr (#offset)) => ctx.ptr_offset(ir, types, env, r, ptr, offset);
    (%r = mem.FunctionPtr (fn id)) => arm.function_addr(ctx.regs.get_one(r), id);
    (%r = mem.CallPtr .. ptr) => {
        let ptr = ctx.regs.get_one(ptr);
        ctx.abi.implement_call(r, ir, env, mc, arm, types, &ctx.regs, true, ctx.state);
        arm.blr(ptr)
    };
    (%r = cf.Goto (@b b_args)) => {
        let b_args = b_args.to_vec();
        create_args_copy(ctx, env, r, ir, types, b, &b_args);
        arm.b(b)
    };
    (%r = cf.Branch cond (@b1 b1_args) (@b2 b2_args)) => {
        if let Some(b) = cond.into_bool() {
            let (target, args) = if b {
                (b1, b1_args.to_vec())
            } else {
                (b2, b2_args.to_vec())
            };
            create_args_copy(ctx, env, r, ir, types, target, &args);
            arm.b(target)
        } else {
            let b1_args = b1_args.to_vec();
            let b2_args = b2_args.to_vec();
            let cond = ctx.regs.get_one(cond);
            ir.add_before(env, r, arm.subs_i32(WZR, cond, 0));
            create_args_copy(ctx, env, r, ir, types, b1, &b1_args);
            ir.add_before(env, r, arm.bcond(b1, Cond::NE as u32));
            create_args_copy(ctx, env, r, ir, types, b2, &b2_args);
            arm.b(b2)
        }
    };
    (%r = cf.Ret value) => {
        ctx.abi.implement_return(value, ir, env, mc, arm, types, &ctx.regs, r, ctx.state);
    };
    (%r = _) => {
        if inst.module() == ctx.main_module {
            ctx.abi.implement_call(r, ir, env, mc, arm, types, &ctx.regs, false, ctx.state);
            let function_id = inst.function_id();
            ir.replace(env, r, arm.bl_function(function_id));
        } else if inst.module() != dialects.arm.id() {
            unreachable!("unhandled instruction at {r}: {}", env.get_inst_name(inst))
        }
    };
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Ext {
    Any,
    /// sign-extend or zero-extend according to the type
    Natural,
    /// always zero-extend
    #[allow(unused)] // TODO: clean up if it's not gonna be used
    Zero,
}

/// Converts the value into a register with the requested extension applied. Assumes a Primitive
/// Ref type (128-bit integers currently not supported)
fn use_val(
    env: &Environment,
    ir: &mut IrModify,
    types: &Types,
    regs: &Slots<MCReg>,
    arm: ModuleOf<Arm>,
    before: Ref,
    value: Ref,
    ext: Ext,
) -> MCReg {
    let ir::Type::Primitive(p) = types[ir.get_ref_ty(value)] else {
        unreachable!("non-primitive used in primitive operation")
    };
    let p = Primitive::try_from(p).unwrap();
    if matches!(p, Primitive::I128 | Primitive::U128) {
        todo!("handle large ints")
    }
    let reg = regs.get_one(value);
    if ext == Ext::Any || p.byte_size().get() >= 4 {
        return reg;
    }
    let class = reg_class_of_primitive(p);
    let (immr, imms) = match p {
        // TODO: decide on exact semantics of I1 in arithmetic, this may be wrong
        Primitive::I1 | Primitive::I8 | Primitive::U8 => {
            // uxtb/sxtb
            (0, 7)
        }
        Primitive::I16 | Primitive::U16 => {
            // uxth/sxth
            (0, 15)
        }
        _ => unreachable!(),
    };
    let sign_extend = ext == Ext::Natural && p.is_signed_int();
    let dst = ir.new_reg::<Reg>(class);
    if sign_extend {
        ir.add_before(env, before, arm.sbfm_32(dst, reg, immr, imms));
    } else {
        ir.add_before(env, before, arm.ubfm_32(dst, reg, immr, imms));
    }
    dst
}

impl<'a> IselCtx<'a, Arm> {
    fn arith<'args, A32: IntoArgs<'args>, A64: IntoArgs<'args>>(
        &mut self,
        env: &Environment,
        ir: &mut IrModify,
        types: &Types,
        r: Ref,
        a: Ref,
        b: Ref,
        ext: Ext,
        op32: impl FnOnce(MCReg, MCReg, MCReg) -> (FunctionId, A32, TypeId),
        op64: impl FnOnce(MCReg, MCReg, MCReg) -> (FunctionId, A64, TypeId),
    ) {
        let dst = self.regs.get_one(r);
        let a = use_val(env, ir, types, &self.regs, self.asm, r, a, ext);
        let b = use_val(env, ir, types, &self.regs, self.asm, r, b, ext);
        if types[ir.get_ref_ty(r)]
            .primitive::<Primitive>()
            .unwrap()
            .byte_size()
            .get()
            == 8
        {
            ir.replace(env, r, op64(dst, a, b));
        } else {
            ir.replace(env, r, op32(dst, a, b));
        }
    }

    fn perform_div(
        &mut self,
        env: &Environment,
        ir: &mut IrModify,
        p: Primitive,
        replace: Ref,
        dst: MCReg,
        a: MCReg,
        b: MCReg,
    ) {
        let arm = self.asm;
        if p.is_signed_int() {
            if p.byte_size().get() == 8 {
                ir.replace(env, replace, arm.sdiv_64(dst, a, b));
            } else {
                ir.replace(env, replace, arm.sdiv_32(dst, a, b));
            }
        } else if p.is_unsigned_int() {
            if p.byte_size().get() == 8 {
                ir.replace(env, replace, arm.udiv_64(dst, a, b));
            } else {
                ir.replace(env, replace, arm.udiv_32(dst, a, b));
            }
        } else {
            todo!("float div")
        }
    }

    fn rotate(
        &mut self,
        env: &Environment,
        ir: &mut IrModify,
        types: &Types,
        left: bool,
        r: Ref,
        a: Ref,
        b: Ref,
    ) {
        use Primitive as P;

        let p: P = types[ir.get_ref_ty(r)].primitive().unwrap();
        if p == P::I1 {
            // 1-bit rotate always ends up with the same value
            return;
        }
        let arm = self.asm;
        let dst = self.regs.get_one(r);
        let a = self.regs.get_one(a);
        let b = self.regs.get_one(b);
        let b = if left {
            // rol is just ror with a negation applied before
            // also use the dst vreg for the result of the neg
            ir.add_before(env, r, arm.sub_r32(dst, WZR, b));
            dst
        } else {
            b
        };
        match p {
            P::U8 | P::I8 => {
                let tmp = ir.new_reg::<Reg>(RegClass::GP32);
                ir.add_before(env, r, arm.bfm_32(tmp, a, 24, 7));
                let shift = ir.new_reg::<Reg>(RegClass::GP32);
                ir.add_before(env, r, arm.and_i32(shift, b, 0, 2)); // and shift, b, #7
                ir.replace(env, r, arm.lsr_r32(dst, tmp, shift));
            }
            P::U16 | P::I16 => {
                let tmp = ir.new_reg::<Reg>(RegClass::GP32);
                ir.add_before(env, r, arm.bfm_32(tmp, a, 16, 15));
                ir.replace(env, r, arm.ror_r32(dst, tmp, b));
            }
            P::U32 | P::I32 => ir.replace(env, r, arm.ror_r32(dst, a, b)),
            P::U64 | P::I64 => ir.replace(env, r, arm.ror_r64(dst, a, b)),
            P::U128 | P::I128 => todo!("128-bit rotate"),
            P::I1 => unreachable!(), // handled above
            P::F32 | P::F64 | P::Ptr => unreachable!(),
        }
    }

    fn load_store(
        &mut self,
        ir: &mut IrModify,
        env: &Environment,
        types: &Types,
        position: Insert,
        load: bool,
        arm: ModuleOf<Arm>,
        value: Ref,
        ptr: Ref,
    ) {
        let ptr: MCReg = if let Some(inst) = ir.get_inst(ptr).as_module(self.mc)
            && inst.inst == Mc::StackValue
        {
            self.remove_use(ptr, ir, env);
            let (_, slot): (MCReg, u32) = ir.typed_args(&inst);
            // stack slot reg will be part of a load/store with an MCRegOffset
            StackSlot::new(slot).into()
        } else {
            self.regs.get_one(ptr)
        };
        load_store_reg(ir, env, types, position, load, &self.regs, arm, value, ptr);
    }

    fn cond(
        &self,
        env: &Environment,
        ir: &mut IrModify,
        types: &Types,
        r: Ref,
        a: Ref,
        b: Ref,
        signed_cond: Cond,
        unsigned_cond: Cond,
    ) {
        let arm = self.asm;
        let a = use_val(env, ir, types, &self.regs, arm, r, a, Ext::Natural);
        let b = use_val(env, ir, types, &self.regs, arm, r, b, Ext::Natural);
        ir.add_before(env, r, arm.subs_r32(WZR, a, b));
        let cond = if types[ir.get_ref_ty(r)]
            .primitive::<Primitive>()
            .unwrap()
            .is_signed_int()
        {
            signed_cond
        } else {
            unsigned_cond
        };
        ir.replace(
            env,
            r,
            arm.csinc_32(self.regs.get_one(r), WZR, WZR, cond as u32),
        )
    }

    fn int_cast(
        &mut self,
        env: &Environment,
        ir: &mut IrModify,
        replace: Ref,
        src: MCReg,
        dst: MCReg,
        from: (ArithClass, Size),
        to: (ArithClass, Size),
    ) {
        use ArithClass::{Float, Signed, Unsigned};
        use Size::{S8, S16, S32, S64, S128};
        let arm = self.asm;
        match (from, to) {
            ((Float, _), _) | (_, (Float, _)) => unreachable!(),
            ((_, S128), _) | (_, (_, S128)) => todo!("128-bit casts"),

            // sign extension
            // sxtb_32
            ((Signed, S8), (_, S16 | S32)) => ir.replace(env, replace, arm.sbfm_32(dst, src, 0, 7)),
            // sxth_32
            ((Signed, S16), (_, S32)) => ir.replace(env, replace, arm.sbfm_32(dst, src, 0, 15)),
            // sxtb_64
            ((Signed, S8), (_, S64)) => ir.replace(env, replace, arm.sbfm_64(dst, src, 0, 7)),
            // sxth_64
            ((Signed, S16), (_, S64)) => ir.replace(env, replace, arm.sbfm_64(dst, src, 0, 15)),
            // sxtw_64
            ((Signed, S32), (_, S64)) => ir.replace(env, replace, arm.sbfm_64(dst, src, 0, 31)),

            // zero extension
            // uxtb_32
            ((Unsigned, S8), (_, S16 | S32)) => {
                ir.replace(env, replace, arm.ubfm_32(dst, src, 0, 7))
            }
            // uxth_32
            ((Unsigned, S16), (_, S32)) => ir.replace(env, replace, arm.ubfm_32(dst, src, 0, 15)),
            // uxtb_64
            ((Unsigned, S8), (_, S64)) => ir.replace(env, replace, arm.ubfm_64(dst, src, 0, 7)),
            // uxth_64
            ((Unsigned, S16), (_, S64)) => ir.replace(env, replace, arm.ubfm_64(dst, src, 0, 15)),
            // uxtw_64
            ((Unsigned, S32), (_, S64)) => ir.replace(env, replace, arm.ubfm_64(dst, src, 0, 31)),

            // trivial same-size or narrowing cast (higher bits are allowed to have garbage)
            // are simply a copy
            (_, (_, S8))
            | ((_, S16 | S32 | S64), (_, S16))
            | ((_, S32 | S64), (_, S32))
            | ((_, S64), (_, S64)) => ir.replace(env, replace, parallel_copy(self.mc, &[dst, src])),
        }
    }

    fn ptr_offset(
        &mut self,
        ir: &mut IrModify,
        _types: &Types,
        env: &Environment,
        r: Ref,
        ptr: Ref,
        offset: u64,
    ) {
        let arm = self.asm;
        let dst = self.regs.get_one(r);
        let ptr = self.regs.get_one(ptr);
        if offset >= (1 << 12) {
            todo!("large pointer offsets")
        }
        ir.replace(env, r, arm.add_i64(dst, ptr, offset as u32));
    }
}

fn create_args_copy(
    ctx: &mut IselCtx<Arm>,
    env: &Environment,
    before: Ref,
    ir: &mut IrModify,
    types: &Types,
    target: BlockId,
    args: &[Ref],
) {
    let arm = ctx.asm;
    ctx.create_args_copy(env, before, ir, types, target, args, |ir, env, reg, b| {
        ir.add_before(env, before, arm.movz_32(reg, 0, b as u32));
    });
}

pub fn load_store_reg(
    ir: &mut IrModify,
    env: &Environment,
    types: &Types,
    position: Insert,
    load: bool,
    regs: &Slots<MCReg>,
    arm: ModuleOf<Arm>,
    value: Ref,
    ptr: MCReg,
) {
    regs.visit_primitive_slots::<Infallible, _>(
        value,
        types[ir.get_ref_ty(value)],
        types,
        env.primitives(),
        |regs, primitive, offset| {
            match primitive {
                Primitive::I1 | Primitive::I8 | Primitive::U8 => {
                    if offset >= (1 << 12) {
                        todo!("irregular/large offsets")
                    }
                    if load {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.ldrb_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    } else {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.strb_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    }
                }
                Primitive::I16 | Primitive::U16 => {
                    if offset % 2 != 0 || offset >= (1 << 13) {
                        todo!("irregular/large offsets")
                    }
                    if load {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.ldrh_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    } else {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.strh_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    }
                }
                Primitive::I32 | Primitive::U32 => {
                    if offset % 4 != 0 || offset >= (1 << 14) {
                        todo!("irregular/large offsets")
                    }
                    if load {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.ldr_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    } else {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.str_32(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    }
                }
                Primitive::I64 | Primitive::U64 | Primitive::Ptr => {
                    if offset % 8 != 0 || offset >= (1 << 15) {
                        todo!("irregular/large offsets")
                    }
                    if load {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.ldr_64(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    } else {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.str_64(regs[0], MCRegOffset(ptr, offset as _)),
                        );
                    }
                }
                Primitive::I128 | Primitive::U128 => {
                    if offset % 8 != 0 || offset >= (1 << 10) {
                        todo!("irregular/large offsets")
                    }
                    if load {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.ldp_64(regs[0], regs[1], MCRegOffset(ptr, offset as i32)),
                        );
                    } else {
                        ir.add_before_or_after(
                            env,
                            position,
                            arm.stp_64(regs[0], regs[1], MCRegOffset(ptr, offset as i32)),
                        );
                    }
                }
                Primitive::F32 | Primitive::F64 => todo!("floats"),
            }
            let size = primitive.byte_size();
            if size.get() == 16 {
            } else {
                debug_assert!(size.get() <= 8);
            }
            Ok(())
        },
    );
}
