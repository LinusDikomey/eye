use std::convert::Infallible;

use ir::{
    BlockGraph, BlockId, Environment, FunctionId, FunctionIr, IntoArgs, Layout, MCReg, MCRegOffset,
    ModuleId, ModuleOf, Primitive, Ref, StackSlot, Type, TypeId, Types,
    dialect::{Arith, Mem, Tuple},
    mc::{Abi, BackendState, Mc, McInst, parallel_copy},
    modify::IrModify,
    rewrite::{ReverseRewriteOrder, Rewrite},
    slots::{self, Slots},
};

use crate::{
    ArithClass, IselCtx, Size,
    arch::x86::{
        Reg, X86,
        isa::{RegBits, RegClass},
    },
    arith_class, int_size_of_ref, primitive_of_ref,
};

// not using proper from_virt function since it can't be const due to trait functions
const NOREG: MCReg = MCReg::from_inner(Reg::none as u32);

impl crate::InstructionSelector<X86> for InstructionSelector {
    fn codegen(
        &self,
        env: &Environment,
        body: &FunctionIr,
        types: &ir::Types,
        main_module: ModuleId,
        abi: &'static dyn Abi<X86>,
        target: &target::Target,
        state: &mut BackendState,
    ) -> FunctionIr {
        let body = body.clone();

        let block_graph = BlockGraph::calculate(&body, env);
        let mut regs = Slots::with_default(&body, types, MCReg::from_virt(0));
        let mut ir = IrModify::new(body);
        for &block in block_graph.postorder().iter().rev() {
            for r in ir
                .get_block_args(block)
                .iter()
                .chain(ir.get_original_block_refs(block).iter())
            {
                // allocate stack for Decls
                if let Some(inst) = ir.get_inst(r).as_module(self.mem)
                    && inst.op() == Mem::Decl
                {
                    let decl_ty: TypeId = ir.typed_args(&inst);
                    let layout = ir::type_layout(types[decl_ty], types, env.primitives());
                    let slot = state.new_stack_slot(layout);
                    let reg = regs.get_one_mut(r);
                    *reg = ir.new_reg::<Reg>(RegClass::GP64);
                    ir.replace(
                        env,
                        r,
                        self.mc.StackValue(*reg, slot.into_inner(), TypeId::PTR),
                    );
                } else if let Some(inst) = ir.get_inst(r).as_module(self.tuple) {
                    match inst.op() {
                        Tuple::MemberValue => {
                            let (tuple, i): (Ref, u32) = ir.typed_args(&inst);
                            let tuple_ty = types[ir.get_ref_ty(tuple)];
                            let Type::Tuple(elems) = tuple_ty else {
                                unreachable!()
                            };
                            let mut tuple_slot_count = 0;
                            let mut elem_slot_offset = 0;
                            let mut elem_slot_count = 0;
                            for (elem, elem_idx) in elems.iter().zip(0..) {
                                let slot_count = slots::slot_count(types[elem], types);
                                if elem_idx == i {
                                    elem_slot_offset = tuple_slot_count;
                                    elem_slot_count = slot_count;
                                }
                                tuple_slot_count += slot_count;
                            }
                            let src = regs.get_idx(tuple);
                            let dst = regs.get_idx(r);
                            regs.copy_value_range(
                                src + elem_slot_offset..src + elem_slot_offset + elem_slot_count,
                                dst,
                            );
                        }
                        Tuple::InsertMember => {
                            let (tuple, i, value): (Ref, u32, Ref) = ir.typed_args(&inst);
                            let tuple_ty = types[ir.get_ref_ty(tuple)];
                            let Type::Tuple(elems) = tuple_ty else {
                                unreachable!()
                            };
                            let mut tuple_slot_count = 0;
                            let mut elem_slot_offset = 0;
                            let mut elem_slot_count = 0;
                            for (elem, elem_idx) in elems.iter().zip(0..) {
                                let slot_count = slots::slot_count(types[elem], types);
                                if elem_idx == i {
                                    elem_slot_offset = tuple_slot_count;
                                    elem_slot_count = slot_count;
                                }
                                tuple_slot_count += slot_count;
                            }
                            let src = regs.get_idx(tuple);
                            let value_src = regs.get_idx(value);
                            let dst = regs.get_idx(r);
                            regs.copy_value_range(src..src + elem_slot_offset, dst);
                            regs.copy_value_range(
                                value_src..value_src + elem_slot_count,
                                dst + elem_slot_offset,
                            );
                            regs.copy_value_range(
                                src + elem_slot_offset + elem_slot_count..src + tuple_slot_count,
                                dst + elem_slot_offset + elem_slot_count,
                            );
                        }
                    }
                    // tuple instructions don't get their own registers as the correct ones where
                    // passed through by copying above
                    continue;
                }
                _ = regs.visit_primitive_slots_mut::<Infallible, _>(
                    r,
                    types[ir.get_ref_ty(r)],
                    types,
                    env.primitives(),
                    |regs, p, _offset| {
                        use Primitive as P;
                        match p {
                            P::I1 | P::I8 | P::U8 => regs[0] = ir.new_reg::<Reg>(RegClass::GP8),
                            P::I16 | P::U16 => regs[0] = ir.new_reg::<Reg>(RegClass::GP16),
                            P::I32 | P::U32 => regs[0] = ir.new_reg::<Reg>(RegClass::GP32),
                            P::I64 | P::U64 | P::Ptr => regs[0] = ir.new_reg::<Reg>(RegClass::GP64),
                            P::F32 => regs[0] = ir.new_reg::<Reg>(RegClass::F32),
                            P::F64 => regs[0] = ir.new_reg::<Reg>(RegClass::F64),
                            P::I128 | P::U128 => todo!(),
                        };
                        Ok(())
                    },
                );
            }
        }

        let args = ir.get_block_args(BlockId::ENTRY);
        abi.implement_params(args, &mut ir, env, self.mc, self.x86, types, &regs, state);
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

// TODO: this really sucks, need a good struct for ir visitors that passes everything used in ir visitor
// and probably another struct for calling cmp_branch
#[allow(clippy::too_many_arguments)]
#[must_use]
fn cmp_branch<
    A1: IntoArgs<'static>,
    F1: Fn(BlockId) -> (FunctionId, A1, TypeId),
    A2: IntoArgs<'static>,
    F2: Fn(BlockId) -> (FunctionId, A2, TypeId),
>(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    block: BlockId,
    cmp_r: Ref,
    r: Ref,
    a: Ref,
    b: Ref,
    b1: BlockId,
    b1_args: Vec<Ref>,
    b2: BlockId,
    b2_args: Vec<Ref>,
    cond_jmp: F1,
    inverse_cond_jmp: F2,
) -> (
    FunctionId,
    impl use<A1, F1, A2, F2> + IntoArgs<'static>,
    TypeId,
) {
    ctx.add_use(a);
    ctx.add_use(b);
    ctx.remove_use(cmp_r, ir, env);
    cmp(ctx, ir, types, env, dialects, cmp_r, a, b);
    branch(
        ctx,
        ir,
        types,
        env,
        dialects,
        block,
        r,
        b1,
        b1_args,
        b2,
        b2_args,
        cond_jmp,
        inverse_cond_jmp,
    )
}

fn branch<
    A1: IntoArgs<'static>,
    F1: Fn(BlockId) -> (FunctionId, A1, TypeId),
    A2: IntoArgs<'static>,
    F2: Fn(BlockId) -> (FunctionId, A2, TypeId),
>(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    block: BlockId,
    r: Ref,
    b1: BlockId,
    b1_args: Vec<Ref>,
    b2: BlockId,
    b2_args: Vec<Ref>,
    cond_jmp: F1,
    inverse_cond_jmp: F2,
) -> (
    FunctionId,
    impl use<A1, F1, A2, F2> + IntoArgs<'static>,
    TypeId,
) {
    let InstructionSelector { x86, mc, .. } = *dialects;
    let next_block = ctx.next_block(block);
    if next_block.is_some_and(|next| next == b1) {
        // if b1 is the next block, we want to invert the condition to only emit one jump
        create_args_copy(
            ctx,
            env,
            r,
            dialects.mc,
            dialects.x86,
            ir,
            types,
            b2,
            &b2_args.to_vec(),
        );
        ir.add_before(env, r, inverse_cond_jmp(b2));
        create_args_copy(ctx, env, r, mc, x86, ir, types, b1, &b1_args.to_vec());
        // the jmp is still emitted (to maintain correct successor info)
        // but will be remvoed during emit
        x86.jmp(b1)
    } else {
        create_args_copy(ctx, env, r, mc, x86, ir, types, b1, &b1_args.to_vec());
        ir.add_before(env, r, cond_jmp(b1));
        create_args_copy(ctx, env, r, mc, x86, ir, types, b2, &b2_args.to_vec());
        x86.jmp(b2)
    }
}

fn create_args_copy(
    ctx: &mut IselCtx<X86>,
    env: &Environment,
    before: Ref,
    mc: ModuleOf<Mc>,
    x86: ModuleOf<X86>,
    ir: &mut IrModify,
    types: &Types,
    target: BlockId,
    args: &[Ref],
) {
    ctx.create_args_copy(
        env,
        before,
        mc,
        ir,
        types,
        target,
        args,
        |ir, env, reg, b| {
            ir.add_before(env, before, x86.mov_ri8(reg, b as u32));
        },
    );
}

ir::visitor! {
    InstructionSelector,
    Rewrite,
    ir, types, inst, block, env, dialects,
    ctx: IselCtx<'_, X86>;

    use builtin: ir::Builtin;
    use arith: ir::dialect::Arith;
    use cf: ir::dialect::Cf;
    use mem: ir::dialect::Mem;
    use tuple: ir::dialect::Tuple;

    use x86: X86;
    use mc: ir::mc::Mc;

    patterns:
    (builtin.Undef) => {
        // don't need to do anything, registers are already allocated
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = arith.Int (#x)) => {
        match int_size_of_ref(r, ir, types) {
            Size::S8 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, x86.mov_ri8(reg, x as i8 as u32));
            }
            Size::S16 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, x86.mov_ri16(reg, x as i16 as u32));
            }
            Size::S32 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, x86.mov_ri32(reg, x as u32));
            }
            Size::S64 => {
                let reg = ctx.regs.get_one(r);
                if x > u32::MAX as u64 {
                    todo!()
                }
                ir.replace(env, r, x86.mov_ri64(reg, x.try_into().expect("todo: 64-bit int consts")));
            }
            Size::S128 => todo!("128 bit ints"),
        }
    };
    (%r = arith.Float (float _f)) => todo!("floats") as ();
    (%r = arith.Neg x) => {
        let size = int_size_of_ref(r, ir, types);
        if size == Size::S128 {
            todo!("128-bit ints")
        }
        let x = ctx.regs.get_one(x);
        let out = ctx.regs.get_one(r);
        match size {
            Size::S8 => {
                ctx.copy(env, r, mc, ir, &[out, x]);
                ir.replace(env, r, x86.neg_r8(out));
            }
            Size::S16 => {
                ctx.copy(env, r, mc, ir, &[out, x]);
                ir.replace(env, r, x86.neg_r16(out));
            }
            Size::S32 => {
                ctx.copy(env, r, mc, ir, &[out, x]);
                ir.replace(env, r, x86.neg_r32(out));
            }
            Size::S64 => {
                ctx.copy(env, r, mc, ir, &[out, x]);
                ir.replace(env, r, x86.neg_r64(out));
            }
            Size::S128 => unreachable!(),
        }
    };
    (%r = arith.Not x) => {
        let out = ctx.regs.get_one(r);
        ctx.copy(env, r, mc, ir, &[out, ctx.regs.get_one(x)]);
        x86.xor_ri8(out, 1)
    };
    (%r = arith.Add a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
        [X86::add_rr8, X86::add_ri8],
        [X86::add_rr16, X86::add_ri16],
        [X86::add_rr32, X86::add_ri32],
        [X86::add_rr64, X86::add_ri64],
    ));
    (%r = arith.Sub a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
        [X86::sub_rr8, X86::sub_ri8],
        [X86::sub_rr16, X86::sub_ri16],
        [X86::sub_rr32, X86::sub_ri32],
        [X86::sub_rr64, X86::sub_ri64],
    ));
    (%r = arith.Mul a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::without_i8(
        [X86::imul_rr16, X86::imul_rri16],
        [X86::imul_rr32, X86::imul_rri32],
        [X86::imul_rr64, X86::imul_rri64],
    ).imm_is_rri());
    (%r = arith.Mul a (arith.Int (#i))) => {
        let primitive = primitive_of_ref(r, ir, types);
        match primitive {
            Primitive::I1 => todo!(),
            Primitive::I8 => {
                let a = ctx.regs.get_one(a);
                let out = ctx.regs.get_one(r);
                ir.add_before(env, r, x86.imul_rri16(out, a, i as _));
                ir.replace_with(env, r, Ref::UNIT);
            }
            Primitive::I16 => {
                let a = ctx.regs.get_one(a);
                let out = ctx.regs.get_one(r);
                ir.replace(env, r, x86.imul_rri16(out, a, i as _));
            }
            Primitive::I32 => todo!(),
            Primitive::I64 => todo!(),
            Primitive::I128 => todo!(),
            Primitive::U8 => todo!(),
            Primitive::U16 => todo!(),
            Primitive::U32 => todo!(),
            Primitive::U64 => todo!(),
            Primitive::U128 => todo!(),
            Primitive::F32 => todo!(),
            Primitive::F64 => todo!(),
            Primitive::Ptr => todo!(),
        }
    };
    (%r = arith.Div a b) => {
        div_mod(ctx, ir, types, env, dialects, r, a, b, true);
    };
    (%r = arith.Rem a b) => {
        div_mod(ctx, ir, types, env, dialects, r, a, b, false);
    };
    (%r = arith.Or a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
        [X86::or_rr8, X86::or_ri8],
        [X86::or_rr16, X86::or_ri16],
        [X86::or_rr32, X86::or_ri32],
        [X86::or_rr64, X86::or_ri64],
    ));
    (%r = arith.And a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
        [X86::and_rr8, X86::and_ri8],
        [X86::and_rr16, X86::and_ri16],
        [X86::and_rr32, X86::and_ri32],
        [X86::and_rr64, X86::and_ri64],
    ));
    (%r = arith.And a b) => {
        x86.and_rr8(ctx.regs.get_one(a), ctx.regs.get_one(b))
    };
    (%r = arith.Eq a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, X86::sete);
    (%r = arith.NE a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, X86::setne);
    (%r = arith.LT a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, CmpOp {
        signed: X86::setl,
        unsigned: X86::setc,
    });
    (%r = arith.GT a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, CmpOp {
        signed: X86::setg,
        unsigned: X86::seta,
    });
    (%r = arith.LE a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, CmpOp {
        signed: X86::setle,
        unsigned: X86::setbe,
    });
    (%r = arith.GE a b) => cmp_op(ctx, ir, types, env, dialects, r, a, b, CmpOp {
        signed: X86::setge,
        unsigned: X86::setnc,
    });
    (%r = arith.Xor a b) => int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
        [X86::xor_rr8, X86::xor_ri8],
        [X86::xor_rr16, X86::xor_ri16],
        [X86::xor_rr32, X86::xor_ri32],
        [X86::xor_rr64, X86::xor_ri64],
    ));
    (%r = arith.Shl a b) => {
        int_bin_op(ctx, ir, types, env, dialects, r, a, b, IntBinOp::new(
            [X86::shl_r8, X86::shl_ri8],
            [X86::shl_r16, X86::shl_ri16],
            [X86::shl_r32, X86::shl_ri32],
            [X86::shl_r64, X86::shl_ri64],
        ).rr_rhs_in(Reg::cl));
    };
    (%r = arith.Shr a b) => todo!("shr") as ();
    (%r = arith.Rol a b) => todo!("rol") as ();
    (%r = arith.Ror a b) => todo!("ror") as ();
    (%r = arith.CastInt x) => {
        // TODO: support large ints
        let src = ctx.regs.get_one(x);
        let dst = ctx.regs.get_one(r);
        match (arith_class(x, ir, types), arith_class(r, ir, types)) {
            ((ArithClass::Float, _), _) | (_, (ArithClass::Float, _)) => unreachable!(),

            // truncate or keep the same size by just doing a mov in the smaller size.
            ((_, Size::S8 | Size::S16 | Size::S32 | Size::S64), (_, Size::S8)) => ir.replace(env, r, x86.mov_rr8(dst, src)),
            ((_, Size::S16 | Size::S32 | Size::S64), (_, Size::S16)) => ir.replace(env, r, x86.mov_rr16(dst, src)),
            ((_, Size::S32 | Size::S64), (_, Size::S32)) => ir.replace(env, r, x86.mov_rr32(dst, src)),
            ((_, Size::S64), (_, Size::S64)) => ir.replace(env, r, x86.mov_rr64(dst, src)),

            // zero extension
            ((ArithClass::Unsigned, Size::S8), (_, Size::S16 | Size::S32 | Size::S64)) => ir.replace(env, r, x86.movzx32_rr8(dst, src)),
            ((ArithClass::Unsigned, Size::S16), (_, Size::S32 | Size::S64)) => ir.replace(env, r, x86.movzx32_rr16(dst, src)),
            ((ArithClass::Unsigned, Size::S32), (_, Size::S64)) => ir.replace(env, r, x86.mov_rr32(dst, src)),

            // sign extension
            ((ArithClass::Signed, Size::S8 | Size::S16), (_, Size::S16 | Size::S32)) => ir.replace(env, r, x86.movsx32_rr8(dst, src)),
            ((ArithClass::Signed, Size::S8), (_, Size::S64)) => ir.replace(env, r, x86.movsx64_rr8(dst, src)),
            ((ArithClass::Signed, Size::S16), (_, Size::S64)) => ir.replace(env, r, x86.movsx64_rr16(dst, src)),
            ((ArithClass::Signed, Size::S32), (_, Size::S64)) => ir.replace(env, r, x86.movsx64_rr32(dst, src)),

            _ => unreachable!(),
        }
    };
    (%r = arith.CastFloat x) => todo!("CastFloat") as ();
    (%r = arith.CastIntToFloat x) => todo!("CastIntToFloat") as ();
    (%r = arith.CastFloatToInt x) => todo!("CastFloatToInt") as ();
    (%r = cf.Goto (@b b_args)) => {
        let b_args = b_args.to_vec();
        create_args_copy(ctx, env, r, mc, x86, ir, types, b, &b_args);
        x86.jmp(b)
    };
    (%r = cf.Branch (%cmp = arith.Eq a b) (@b1 b1_args) (@b2 b2_args)) if ctx.single_use(cmp) => {
        // PERF: cloning the args here
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        cmp_branch(ctx, ir, types, env, dialects, block, cmp, r, a, b, b1, b1_args, b2, b2_args,
            |b| x86.je(b),
            |b| x86.jne(b),
        )
    };
    (%r = cf.Branch (%cmp = arith.LT a b) (@b1 b1_args) (@b2 b2_args)) if ctx.single_use(cmp) => {
        // PERF: cloning the args here
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        cmp_branch(ctx, ir, types, env, dialects, block, cmp, r, a, b, b1, b1_args, b2, b2_args,
            |b| x86.jl(b),
            |b| x86.jge(b),
        )
    };
    (%r = cf.Branch (%cmp = arith.GT a b) (@b1 b1_args) (@b2 b2_args)) if ctx.single_use(cmp) => {
        // PERF: cloning the args here
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        cmp_branch(ctx, ir, types, env, dialects, block, cmp, r, a, b, b1, b1_args, b2, b2_args,
            |b| x86.jg(b),
            |b| x86.jle(b),
        )
    };
    (%r = cf.Branch (%cmp = arith.LE a b) (@b1 b1_args) (@b2 b2_args)) if ctx.single_use(cmp) => {
        // PERF: cloning the args here
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        cmp_branch(ctx, ir, types, env, dialects, block, cmp, r, a, b, b1, b1_args, b2, b2_args,
            |b| x86.jle(b),
            |b| x86.jg(b),
        )
    };
    (%r = cf.Branch (%cmp = arith.GE a b) (@b1 b1_args) (@b2 b2_args)) if ctx.single_use(cmp) => {
        // PERF: cloning the args here
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        cmp_branch(ctx, ir, types, env, dialects, block, cmp, r, a, b, b1, b1_args, b2, b2_args,
            |b| x86.jge(b),
            |b| x86.jl(b),
        )
    };
    (%r = cf.Branch cond (@b1 b1_args) (@b2 b2_args)) => {
        if let Some(b) = cond.into_bool() {
            let (target, args) = if b { (b1, b1_args.to_vec()) } else { (b2, b2_args.to_vec()) };
            create_args_copy(ctx, env, r, mc, x86, ir, types, target, &args);
            ir.replace(env, r, x86.jmp(target));
            return Some(None);
        }
        let cond = ctx.regs.get_one(cond);
        let b1_args = b1_args.to_vec();
        let b2_args = b2_args.to_vec();
        ir.add_before(env, r, x86.test_rr8(cond, cond));
        branch(ctx, ir, types, env, dialects, block, r, b1, b1_args, b2, b2_args, |b| x86.jne(b), |b| x86.je(b))
    };
    (%r = cf.Ret value) => {
        ctx.abi.implement_return(value, ir, env, mc, x86, types, &ctx.regs, r, ctx.state);
    };
    (%r = mc.StackValue _ (#slot)) => {
        let out = ctx.regs.get_one(r);
        x86.lea_rm64(out, MCRegOffset(StackSlot::new(slot as u32).into(), 0), NOREG, 1)
    };
    (%r = mem.Decl (type ty)) => {
        unreachable!() as ()
    };
    (%r = mem.Store dst (%load = mem.Load src))
        if ctx.single_use(load) && can_fold_memory_op(ir, env, load, (block, r)) =>
    {
        // Load -> Store gets lowered to a memcpy

        // FIXME: this is technically broken since the addresses might overlap. In the future,
        // this should probably be taken care of by an optimization pass that uses aliasing info.
        // Right now, since spilling is unimplemented, this is important to make some functions
        // work at all.
        let layout = ir::type_layout(types[ir.get_ref_ty(load)], types, env.primitives());
        implement_memcpy(ctx, ir, env, dialects, src, dst, r, layout);
        ctx.remove_use(load, ir, env);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.Load ptr) => {
        let ty = types[ir.get_ref_ty(r)];
        let addr_mode = AddrMode::from_ptr_ref(ctx, ir, types, env, dialects, ptr);
        ctx.regs.visit_primitive_slots::<Infallible, _>(
            r, ty, types, env.primitives(),
            |regs, primitive, offset| {
                let offset = offset.try_into().expect("TODO: handle large offsets");
                let a = addr_mode.add_offset(offset).unwrap_or_else(|| {
                    ctx.add_use(ptr);
                    AddrMode::trivial(ctx.regs.get_one(ptr))
                });
                match primitive {
                    Primitive::I1 | Primitive::I8 | Primitive::U8 => {
                        ir.add_before(env, r, x86.mov_rm8(regs[0], MCRegOffset(a.base, a.offset), a.index, a.scale()));
                    }
                    Primitive::I16 | Primitive::U16 => {
                        ir.add_before(env, r, x86.mov_rm16(regs[0], MCRegOffset(a.base, a.offset), a.index, a.scale()));
                    }
                    Primitive::I32 | Primitive::U32 => {
                        ir.add_before(env, r, x86.mov_rm32(regs[0], MCRegOffset(a.base, a.offset), a.index, a.scale()));
                    }
                    Primitive::I64 | Primitive::U64 | Primitive::Ptr => {
                        ir.add_before(env, r, x86.mov_rm64(regs[0], MCRegOffset(a.base, a.offset), a.index, a.scale()));
                    }
                    Primitive::F32 | Primitive::F64 => todo!("load floats"),
                    Primitive::I128 | Primitive::U128 => todo!("load 128-bit integers"),
                }
                Ok(())
            }
        );
        ctx.remove_use(ptr, ir, env);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.Store ptr value) => {
        let ty = types[ir.get_ref_ty(value)];
        let addr_mode = AddrMode::from_ptr_ref(ctx, ir, types, env, dialects, ptr);
        ctx.regs.visit_primitive_slots::<Infallible, _>(
            value, ty, types, env.primitives(),
            |regs, primitive, offset| {
                let offset = offset.try_into().expect("TODO: handle large offsets");
                let a = addr_mode.add_offset(offset).unwrap_or_else(|| {
                    ctx.add_use(ptr);
                    AddrMode::trivial(ctx.regs.get_one(ptr))
                });
                match primitive {
                        Primitive::I1 | Primitive::I8 | Primitive::U8 => {
                            ir.add_before(env, r, x86.mov_mr8(MCRegOffset(a.base, a.offset), a.index, a.scale(), regs[0]));
                        }
                        Primitive::I16 | Primitive::U16 => {
                            ir.add_before(env, r, x86.mov_mr16(MCRegOffset(a.base, a.offset), a.index, a.scale(), regs[0]));
                        }
                        Primitive::I32 | Primitive::U32 => {
                            ir.add_before(env, r, x86.mov_mr32(MCRegOffset(a.base, a.offset), a.index, a.scale(), regs[0]));
                        }
                        Primitive::I64 | Primitive::U64 | Primitive::Ptr => {
                            ir.add_before(env, r, x86.mov_mr64(MCRegOffset(a.base, a.offset), a.index, a.scale(), regs[0]));
                        }
                        Primitive::F32 | Primitive::F64 => todo!("store floats"),
                        Primitive::I128 | Primitive::U128 => todo!("store 128-bit integers"),
                }
                Ok(())
            }
        );
        ctx.remove_use(ptr, ir, env);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.MemberPtr ptr (type tuple_ty) (#idx)) => {
        let Type::Tuple(elem_types) = types[tuple_ty] else {
            unreachable!()
        };
        let offset = ir::offset_in_tuple(elem_types, idx as u32, types, env.primitives());
        ptr_offset(ctx, ir, types, env, dialects, r, ptr, offset);
    };
    (%r = mem.IntToPtr x) => {
        let src = ctx.regs.get_one(x);
        let dst = ctx.regs.get_one(r);
        match arith_class(x, ir, types) {
            (ArithClass::Unsigned, Size::S8) => ir.replace(env, r, x86.movzx32_rr8(dst, src)),
            (ArithClass::Unsigned, Size::S16) => ir.replace(env, r, x86.movzx32_rr16(dst, src)),
            (ArithClass::Unsigned, Size::S32) => ir.replace(env, r, x86.mov_rr32(dst, src)),
            (ArithClass::Signed, Size::S8) => ir.replace(env, r, x86.movsx64_rr8(dst, src)),
            (ArithClass::Signed, Size::S16) => ir.replace(env, r, x86.movsx64_rr16(dst, src)),
            (ArithClass::Signed, Size::S32) => ir.replace(env, r, x86.movsx64_rr32(dst, src)),
            (_, Size::S64) => ir.replace(env, r, parallel_copy(mc, &[dst, src])),
            (_, Size::S128) => todo!(),
            (ArithClass::Float, _) => unreachable!(),
        }
    };
    (%r = mem.PtrToInt x) => {
        let src = ctx.regs.get_one(x);
        let dst = ctx.regs.get_one(r);
        match arith_class(r, ir, types).1 {
            Size::S8 => ir.replace(env, r, x86.mov_rr8(dst, src)),
            Size::S16 => ir.replace(env, r, x86.mov_rr16(dst, src)),
            Size::S32 => ir.replace(env, r, x86.mov_rr32(dst, src)),
            Size::S64 => ir.replace(env, r, parallel_copy(mc, &[dst, src])),
            _ => todo!(),
        }
    };
    (%r = mem.Global (global id)) => x86.lea_global(ctx.regs.get_one(r), id);
    (%r = mem.ArrayIndex array_ptr (type elem_ty) (%int = arith.Int (#n))) => {
        ctx.remove_use(int, ir, env);
        let stride = ir::type_layout(types[elem_ty], types, env.primitives()).stride();
        // if the stride overflows an i64, it would have been out of bounds anyways
        let offset = stride.saturating_mul(n);
        ptr_offset(ctx, ir, types, env, dialects, r, array_ptr, offset);
    };
    (%r = mem.ArrayIndex array_ptr (type elem_ty) idx) => {
        // CODEGEN: use more efficient addressing modes
        let stride = ir::type_layout(types[elem_ty], types, env.primitives()).stride();
        let array_ptr = ctx.regs.get_one(array_ptr);
        let idx = ctx.regs.get_one(idx);
        let dst = ctx.regs.get_one(r);
        let stride = stride.try_into().expect("TODO: support large array stride");
        // dst = idx * stride
        ir.add_before(env, r, x86.imul_rri64(dst, idx, stride));
        // dst += array_ptr
        x86.add_rr64(dst, array_ptr)
    };
    (%r = mem.Offset ptr (#offset)) => {
        ptr_offset(ctx, ir, types, env, dialects, r, ptr, offset)
    };
    (%r = mem.FunctionPtr (fn id)) => {
        let dst = ctx.regs.get_one(r);
        x86.lea_function(dst, id)
    };
    (%r = mem.CallPtr .. ptr) => {
        let ptr = ctx.regs.get_one(ptr);
        ctx.abi.implement_call(r, ir, env, mc, x86, types, &ctx.regs, true, ctx.state);
        x86.call_r64(ptr)
    };
    (%r = tuple.MemberValue tuple (#element)) => {
        // handled by register creation before isel
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = tuple.InsertMember tuple (#element) value) => {
        // handled by register creation before isel
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = _) => {
        if inst.module() == ctx.main_module {
            ctx.abi.implement_call(r, ir, env, mc, x86, types, &ctx.regs, false, ctx.state);
            let function_id = ir::FunctionId {
                module: inst.module(),
                function: inst.function(),
            };
            ir.replace(env, r, x86.call_function(function_id));
        } else if inst.module() != dialects.x86.id() {
            // all instructions should be handled
            unreachable!("unhandled instruction at {r}: {}", env.get_inst_name(inst));
        }
    };
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum AddrScale {
    One,
    Two,
    Four,
    Eight,
}
impl TryFrom<u64> for AddrScale {
    type Error = ();
    fn try_from(value: u64) -> Result<Self, Self::Error> {
        Ok(match value {
            1 => Self::One,
            2 => Self::Two,
            4 => Self::Four,
            8 => Self::Eight,
            _ => return Err(()),
        })
    }
}

fn can_fold_memory_op(
    ir: &IrModify,
    env: &Environment,
    memory: Ref,
    usage: (BlockId, Ref),
) -> bool {
    // only fold if the memory op is in the same block
    if !ir.is_ref_in_block(memory, usage.0) {
        return false;
    }
    debug_assert!(memory.idx() < usage.1.idx());
    // if there are any impure instructions inbetween the memory op and the usage site, they might
    // interfere
    for i in memory.idx() + 1..usage.1.idx() {
        let inst = ir.get_inst(Ref::index(i as u32));
        if !env[inst.module()][inst.function()].flags().pure() {
            return false;
        }
    }
    true
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct AddrMode {
    base: MCReg,
    offset: i32,
    index: MCReg,
    scale: AddrScale,
}
impl AddrMode {
    pub const fn trivial(base: MCReg) -> Self {
        Self {
            base,
            offset: 0,
            index: NOREG,
            scale: AddrScale::One,
        }
    }

    pub fn scale(&self) -> u32 {
        match self.scale {
            AddrScale::One => 1,
            AddrScale::Two => 2,
            AddrScale::Four => 4,
            AddrScale::Eight => 8,
        }
    }

    pub fn from_ptr_ref(
        ctx: &IselCtx<X86>,
        ir: &mut IrModify,
        types: &Types,
        env: &Environment,
        dialects: &InstructionSelector,
        addr_ref: Ref,
    ) -> Self {
        // TODO: check range from usage site to addr and see if there
        // are any interfering ops (only allow same block, no stores/calls in between)
        let InstructionSelector { mem, arith, mc, .. } = *dialects;
        let inst = ir.get_inst(addr_ref);
        if let Some(inst) = inst.as_module(mc)
            && inst.op() == Mc::StackValue
        {
            let (_ptr, slot): (MCReg, u32) = ir.typed_args(&inst);
            return Self {
                base: StackSlot::new(slot).into(),
                offset: 0,
                index: NOREG,
                scale: AddrScale::One,
            };
        }
        if let Some(inst) = inst.as_module(mem) {
            match inst.op() {
                Mem::Offset => {
                    let (ptr, offset): (Ref, u32) = ir.typed_args(&inst);
                    return Self::from_ptr_ref_with_offset(
                        ctx,
                        ir,
                        types,
                        env,
                        dialects,
                        ptr,
                        offset as i32,
                    );
                }
                Mem::MemberPtr => {
                    let (ptr, tuple_ty, idx): (Ref, TypeId, u32) = ir.typed_args(&inst);
                    let Type::Tuple(elem_types) = types[tuple_ty] else {
                        unreachable!()
                    };
                    let offset = ir::offset_in_tuple(elem_types, idx, types, env.primitives());
                    if let Ok(offset) = offset.try_into() {
                        return Self::from_ptr_ref_with_offset(
                            ctx, ir, types, env, dialects, ptr, offset,
                        );
                    }
                }
                Mem::ArrayIndex => {
                    let (ptr, elem_ty, idx): (Ref, TypeId, Ref) = ir.typed_args(&inst);
                    let stride = ir::type_layout(types[elem_ty], types, env.primitives()).stride();
                    if let Some(idx_inst) = ir.get_inst(idx).as_module(arith) {
                        // constant offset
                        if idx_inst.op() == Arith::Int {
                            let idx: u64 = ir.typed_args(&idx_inst);
                            if let Some(offset) =
                                idx.checked_mul(stride).and_then(|i| i.try_into().ok())
                            {
                                return Self::from_ptr_ref_with_offset(
                                    ctx, ir, types, env, dialects, ptr, offset,
                                );
                            }
                        }
                    }
                    if let Ok(scale) = AddrScale::try_from(stride) {
                        ctx.add_use(ptr);
                        ctx.add_use(idx);
                        let (base, offset) =
                            Self::from_ptr_ref_offset_only(ctx, ir, types, env, dialects, ptr);
                        let index = ctx.regs.get_one(idx);
                        ir.update_reg_class::<Reg>(index, RegClass::into_index);
                        return Self {
                            base,
                            offset,
                            index,
                            scale,
                        };
                    }
                }
                // Mem::FunctionPtr => {}
                _ => {}
            }
        }
        ctx.add_use(addr_ref);
        Self::trivial(ctx.regs.get_one(addr_ref))
    }

    fn from_ptr_ref_offset_only(
        ctx: &IselCtx<X86>,
        ir: &mut IrModify,
        types: &Types,
        env: &Environment,
        dialects: &InstructionSelector,
        ptr: Ref,
    ) -> (MCReg, i32) {
        let InstructionSelector { mem, arith, mc, .. } = *dialects;
        let inst = ir.get_inst(ptr);
        let handle_inner = |ctx: &IselCtx<X86>, ir, ptr: Ref, offset: i32| {
            let (inner_ptr, inner_offset) =
                Self::from_ptr_ref_offset_only(ctx, ir, types, env, dialects, ptr);
            let Some(offset) = offset.checked_add(inner_offset) else {
                return (ctx.regs.get_one(ptr), offset);
            };
            (inner_ptr, offset)
        };
        if let Some(inst) = inst.as_module(mc)
            && inst.op() == Mc::StackValue
        {
            let (_addr, slot): (MCReg, u32) = ir.typed_args(&inst);
            return (StackSlot::new(slot).into(), 0);
        } else if let Some(inst) = inst.as_module(mem) {
            match inst.op() {
                Mem::Offset => {
                    let (ptr, offset): (Ref, u64) = ir.typed_args(&inst);
                    let offset = offset as i64;
                    if let Ok(offset) = offset.try_into() {
                        return handle_inner(ctx, ir, ptr, offset);
                    }
                }
                Mem::MemberPtr => {
                    let (ptr, tuple_ty, idx): (Ref, TypeId, u32) = ir.typed_args(&inst);
                    let Type::Tuple(elem_types) = types[tuple_ty] else {
                        unreachable!()
                    };
                    let offset = ir::offset_in_tuple(elem_types, idx, types, env.primitives());
                    if let Ok(offset) = offset.try_into() {
                        return handle_inner(ctx, ir, ptr, offset);
                    }
                }
                Mem::ArrayIndex => {
                    let (ptr, elem_ty, idx): (Ref, TypeId, Ref) = ir.typed_args(&inst);
                    let stride = ir::type_layout(types[elem_ty], types, env.primitives()).stride();
                    if let Some(idx_inst) = ir.get_inst(idx).as_module(arith)
                        && idx_inst.op() == Arith::Int
                    {
                        let idx: u64 = ir.typed_args(&idx_inst);
                        if let Some(offset) =
                            idx.checked_mul(stride).and_then(|i| i.try_into().ok())
                        {
                            return handle_inner(ctx, ir, ptr, offset);
                        }
                    }
                }
                _ => {}
            }
        }
        ctx.add_use(ptr);
        (ctx.regs.get_one(ptr), 0)
    }

    fn from_ptr_ref_with_offset(
        ctx: &IselCtx<X86>,
        ir: &mut IrModify,
        types: &Types,
        env: &Environment,
        dialects: &InstructionSelector,
        ptr: Ref,
        offset: i32,
    ) -> Self {
        let inner = Self::from_ptr_ref(ctx, ir, types, env, dialects, ptr);
        inner.add_offset(offset).unwrap_or_else(|| {
            ctx.add_use(ptr);
            Self::trivial(ctx.regs.get_one(ptr))
        })
    }

    #[must_use]
    pub fn add_offset(self, offset: i32) -> Option<Self> {
        Some(Self {
            offset: self.offset.checked_add(offset)?,
            ..self
        })
    }
}

/// Contains pairs of register-register and register-immediate forms of the instructions.
/// 8 and 16-bit forms may not be available/efficient to use, they will be handled with
/// sign/zero-extension.
/// Additionally, the ri form is instead rri (dst = r _ i) when `imm_is_rri` is set
struct IntBinOp {
    i8: Option<[X86; 2]>,
    i16: Option<[X86; 2]>,
    i32: [X86; 2],
    i64: [X86; 2],
    imm_is_rri: bool,
    /// setting this means the rr op is actually r with a fixed rhs register
    rr_rhs_in: Option<Reg>,
}
impl IntBinOp {
    fn new(i8: [X86; 2], i16: [X86; 2], i32: [X86; 2], i64: [X86; 2]) -> Self {
        Self {
            i8: Some(i8),
            i16: Some(i16),
            i32,
            i64,
            imm_is_rri: false,
            rr_rhs_in: None,
        }
    }

    fn without_i8(i16: [X86; 2], i32: [X86; 2], i64: [X86; 2]) -> Self {
        Self {
            i8: None,
            i16: Some(i16),
            i32,
            i64,
            imm_is_rri: false,
            rr_rhs_in: None,
        }
    }

    #[allow(unused)] // TODO: remove once it is used
    fn without_i8_i16(i32: [X86; 2], i64: [X86; 2]) -> Self {
        Self {
            i8: None,
            i16: None,
            i32,
            i64,
            imm_is_rri: false,
            rr_rhs_in: None,
        }
    }

    fn imm_is_rri(mut self) -> Self {
        self.imm_is_rri = true;
        self
    }

    fn rr_rhs_in(mut self, r: Reg) -> Self {
        self.rr_rhs_in = Some(r);
        self
    }
}
fn int_bin_op(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    r: Ref,
    a: Ref,
    b: Ref,
    ops: IntBinOp,
) {
    let InstructionSelector { mc, x86, .. } = *dialects;
    {
        let primitive = primitive_of_ref(r, ir, types);
        let ([op_rr, op_ri], extension_op) = match primitive {
            Primitive::I1 => todo!(),
            Primitive::I8 | Primitive::U8 if let Some(i8) = ops.i8 => (i8, None),
            // 8-bit extended to 16/32
            Primitive::I8 | Primitive::U8 => {
                let signed = primitive == Primitive::I8;
                if let Some(i16) = ops.i16 {
                    (
                        i16,
                        Some((
                            if signed {
                                X86::movsx16_rr8
                            } else {
                                X86::movzx16_rr8
                            },
                            RegClass::GP16,
                        )),
                    )
                } else {
                    (
                        ops.i32,
                        Some((
                            if signed {
                                X86::movsx32_rr8
                            } else {
                                X86::movzx32_rr8
                            },
                            RegClass::GP32,
                        )),
                    )
                }
            }
            Primitive::I16 | Primitive::U16 if let Some(i16) = ops.i16 => (i16, None),
            // 16-bit extended to 32
            Primitive::I16 | Primitive::U16 => {
                let signed = primitive == Primitive::I16;
                (
                    ops.i32,
                    Some((
                        if signed {
                            X86::movsx32_rr16
                        } else {
                            X86::movzx32_rr16
                        },
                        RegClass::GP32,
                    )),
                )
            }
            Primitive::I32 | Primitive::U32 => (ops.i32, None),
            Primitive::I64 | Primitive::U64 => (ops.i64, None),
            Primitive::I128 | Primitive::U128 => todo!("128-bit add"),
            Primitive::F32 => todo!(),
            Primitive::F64 => todo!(),
            Primitive::Ptr => unreachable!(),
        };

        // gets the register of an operand with potential sign/zero extension applied to get the
        // correct size for the opcode
        let get_final_reg = |ctx: &mut IselCtx<X86>, ir: &mut IrModify, arg: Ref| {
            let reg = ctx.regs.get_one(arg);
            if let Some((ext_op, class)) = extension_op {
                let new_reg = ir.new_reg::<Reg>(class);
                ir.add_before(env, r, (x86.id_of(ext_op), (new_reg, reg), TypeId::UNIT));
                new_reg
            } else {
                reg
            }
        };

        let out = ctx.regs.get_one(r);
        let a = get_final_reg(ctx, ir, a);

        if let Some(c) = ir
            .get_inst(b)
            .as_module(dialects.arith)
            .and_then(|inst| (inst.op() == Arith::Int).then(|| ir.typed_args::<u32, _>(&inst)))
        {
            if ops.imm_is_rri {
                ir.replace(
                    env,
                    r,
                    (
                        FunctionId::new(x86.id(), op_ri.id()),
                        (out, a, c),
                        TypeId::UNIT,
                    ),
                );
            } else {
                // TODO: this might not be correct since the copy is performed in the size
                // of the destination non-extended
                ctx.copy(env, r, mc, ir, &[out, a]);
                ir.replace(
                    env,
                    r,
                    (
                        FunctionId::new(x86.id(), op_ri.id()),
                        (out, c),
                        TypeId::UNIT,
                    ),
                );
            }
            ctx.remove_use(b, ir, env);
        } else {
            let b = get_final_reg(ctx, ir, b);
            if let Some(b_dst) = ops.rr_rhs_in {
                debug_assert!(
                    op_rr.implicit_use(ctx.abi) & b_dst.bit() != RegBits::new(),
                    "The operation implicitly using the rr_rhs should be marked as using it in implicit_use"
                );
                ctx.copy(env, r, mc, ir, &[out, a, MCReg::from_phys(b_dst), b]);
                ir.replace(
                    env,
                    r,
                    (FunctionId::new(x86.id(), op_rr.id()), out, TypeId::UNIT),
                );
            } else {
                ctx.copy(env, r, mc, ir, &[out, a]);
                ir.replace(
                    env,
                    r,
                    (
                        FunctionId::new(x86.id(), op_rr.id()),
                        (out, b),
                        TypeId::UNIT,
                    ),
                );
            }
        }
    }
}

struct CmpOp {
    signed: X86,
    unsigned: X86,
}
impl From<X86> for CmpOp {
    fn from(value: X86) -> Self {
        Self {
            signed: value,
            unsigned: value,
        }
    }
}

fn cmp(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    before: Ref,
    a: Ref,
    b: Ref,
) {
    let (_, size) = arith_class(a, ir, types);
    let cmp_op = match size {
        Size::S8 => X86::cmp_rr8,
        Size::S16 => X86::cmp_rr16,
        Size::S32 => X86::cmp_rr32,
        Size::S64 => X86::cmp_rr64,
        Size::S128 => todo!(),
    };
    let a = ctx.regs.get_one(a);
    let b = ctx.regs.get_one(b);
    ir.add_before(
        env,
        before,
        (
            FunctionId::new(dialects.x86.id(), cmp_op.id()),
            (a, b),
            TypeId::UNIT,
        ),
    );
}

fn cmp_op(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    r: Ref,
    a: Ref,
    b: Ref,
    ops: impl Into<CmpOp>,
) {
    let ops = ops.into();
    let (class, _) = arith_class(a, ir, types);
    cmp(ctx, ir, types, env, dialects, r, a, b);
    let after_cmp_op = match class {
        ArithClass::Signed => ops.signed,
        ArithClass::Unsigned => ops.unsigned,
        ArithClass::Float => todo!("floats"),
    };
    let out = ctx.regs.get_one(r);
    ir.replace(
        env,
        r,
        (
            FunctionId::new(dialects.x86.id(), after_cmp_op.id()),
            out,
            TypeId::UNIT,
        ),
    );
}

fn ptr_offset(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    r: Ref,
    ptr: Ref,
    offset: u64,
) {
    let InstructionSelector { x86, mc, .. } = *dialects;
    let dst = ctx.regs.get_one(r);
    if let Ok(offset) = offset.try_into() {
        let a = AddrMode::from_ptr_ref_with_offset(ctx, ir, types, env, dialects, ptr, offset);
        ir.replace(
            env,
            r,
            x86.lea_rm64(dst, MCRegOffset(a.base, a.offset), a.index, a.scale()),
        );
        return;
    }
    let offset = offset.try_into().expect("TODO: handle 64-bit offsets");
    let src = ctx.regs.get_one(ptr);
    ctx.copy(env, r, mc, ir, &[dst, src]);
    if offset == 0 {
        ir.delete(env, r);
    } else {
        ir.replace(env, r, x86.add_ri64(dst, offset));
    }
}

fn implement_memcpy(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    env: &Environment,
    dialects: &InstructionSelector,
    src: Ref,
    dst: Ref,
    before: Ref,
    layout: Layout,
) {
    let InstructionSelector { x86, .. } = *dialects;
    // TODO: this should just call memcpy beyond a certain size
    let mut offset: i32 = 0;
    ctx.add_use(src);
    ctx.add_use(dst);
    let src = ctx.regs.get_one(src);
    let dst = ctx.regs.get_one(dst);
    let mut tmp = None;
    let size: i32 = layout.size.try_into().expect("TODO: large memcpy");
    while size - offset >= 8 {
        let tmp = *tmp.get_or_insert_with(|| ir.new_reg::<Reg>(RegClass::GP64));
        ir.add_before(
            env,
            before,
            x86.mov_rm64(tmp, MCRegOffset(src, offset), NOREG, 1),
        );
        ir.add_before(
            env,
            before,
            x86.mov_mr64(MCRegOffset(dst, offset), NOREG, 1, tmp),
        );
        offset += 8;
    }
    if size - offset >= 4 {
        let tmp = *tmp.get_or_insert_with(|| ir.new_reg::<Reg>(RegClass::GP32));
        ir.add_before(
            env,
            before,
            x86.mov_rm32(tmp, MCRegOffset(src, offset), NOREG, 1),
        );
        ir.add_before(
            env,
            before,
            x86.mov_mr32(MCRegOffset(dst, offset), NOREG, 1, tmp),
        );
        offset += 4;
    }
    if size - offset >= 2 {
        let tmp = *tmp.get_or_insert_with(|| ir.new_reg::<Reg>(RegClass::GP16));
        ir.add_before(
            env,
            before,
            x86.mov_rm16(tmp, MCRegOffset(src, offset), NOREG, 1),
        );
        ir.add_before(
            env,
            before,
            x86.mov_mr16(MCRegOffset(dst, offset), NOREG, 1, tmp),
        );
        offset += 2;
    }
    if size - offset >= 1 {
        let tmp = *tmp.get_or_insert_with(|| ir.new_reg::<Reg>(RegClass::GP8));
        ir.add_before(
            env,
            before,
            x86.mov_rm8(
                tmp,
                MCRegOffset(src, offset),
                MCReg::from_phys(Reg::none),
                0,
            ),
        );
        ir.add_before(
            env,
            before,
            x86.mov_mr8(MCRegOffset(dst, offset), NOREG, 1, tmp),
        );
    }
}

fn div_mod(
    ctx: &mut IselCtx<X86>,
    ir: &mut IrModify,
    types: &Types,
    env: &Environment,
    dialects: &InstructionSelector,
    r: Ref,
    a: Ref,
    b: Ref,
    is_div: bool,
) {
    let InstructionSelector { x86, mc, .. } = *dialects;
    let primitive = primitive_of_ref(r, ir, types);
    let signed = primitive.is_signed_int();
    let clear_upper = |ir: &mut IrModify| {
        ir.add_before(
            env,
            r,
            x86.xor_rr32(MCReg::from_phys(Reg::edx), MCReg::from_phys(Reg::edx)),
        );
    };
    match primitive {
        Primitive::I1 => todo!(),
        Primitive::I8 | Primitive::U8 => {
            ir.add_before(
                env,
                r,
                parallel_copy(mc, &[MCReg::from_phys(Reg::al), ctx.regs.get_one(a)]),
            );
            if signed {
                ir.add_before(env, r, x86.cbw());
                ir.replace(env, r, x86.idiv_r8(ctx.regs.get_one(b)));
            } else {
                ir.add_before(env, r, x86.mov_ri8(MCReg::from_phys(Reg::ah), 0));
                ir.replace(env, r, x86.div_r8(ctx.regs.get_one(b)));
            }
            let result = MCReg::from_phys(if is_div { Reg::al } else { Reg::dl });
            ir.add_after(env, r, parallel_copy(mc, &[ctx.regs.get_one(r), result]));
        }
        Primitive::I16 | Primitive::U16 => {
            ir.add_before(
                env,
                r,
                parallel_copy(mc, &[MCReg::from_phys(Reg::ax), ctx.regs.get_one(a)]),
            );
            if signed {
                ir.add_before(env, r, x86.cwd());
                ir.replace(env, r, x86.idiv_r16(ctx.regs.get_one(b)));
            } else {
                clear_upper(ir);
                ir.replace(env, r, x86.div_r16(ctx.regs.get_one(b)));
            }
            let result = MCReg::from_phys(if is_div { Reg::ax } else { Reg::dx });
            ir.add_after(env, r, parallel_copy(mc, &[ctx.regs.get_one(r), result]));
        }
        Primitive::I32 | Primitive::U32 => {
            ir.add_before(
                env,
                r,
                parallel_copy(mc, &[MCReg::from_phys(Reg::eax), ctx.regs.get_one(a)]),
            );
            if signed {
                ir.add_before(env, r, x86.cdq());
                ir.replace(env, r, x86.idiv_r32(ctx.regs.get_one(b)));
            } else {
                clear_upper(ir);
                ir.replace(env, r, x86.div_r32(ctx.regs.get_one(b)));
            }
            let result = MCReg::from_phys(if is_div { Reg::eax } else { Reg::edx });
            ir.add_after(env, r, parallel_copy(mc, &[ctx.regs.get_one(r), result]));
        }
        Primitive::I64 | Primitive::U64 => {
            ir.add_before(
                env,
                r,
                parallel_copy(mc, &[MCReg::from_phys(Reg::rax), ctx.regs.get_one(a)]),
            );
            if signed {
                ir.add_before(env, r, x86.cqo());
                ir.replace(env, r, x86.idiv_r64(ctx.regs.get_one(b)));
            } else {
                clear_upper(ir);
                ir.replace(env, r, x86.div_r64(ctx.regs.get_one(b)));
            }
            let result = MCReg::from_phys(if is_div { Reg::rax } else { Reg::rdx });
            ir.add_after(env, r, parallel_copy(mc, &[ctx.regs.get_one(r), result]));
        }
        Primitive::I128 | Primitive::U128 => todo!("128-bit div"),
        Primitive::F32 | Primitive::F64 => todo!("float div"),
        Primitive::Ptr => unreachable!(),
    }
}
