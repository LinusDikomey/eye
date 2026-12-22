use std::convert::Infallible;

use ir::{
    BlockGraph, BlockId, Environment, MCReg, MCRegOffset, ModuleOf, Primitive, Ref, StackSlot,
    Types,
    mc::{BackendState, Mc},
    modify::{Insert, IrModify},
    rewrite::{ReverseRewriteOrder, Rewrite},
    slots::Slots,
};

use crate::{
    IselCtx, Size,
    arch::{
        arm::isa::{Arm, Cond, Reg, RegClass, WZR},
        prepare_isel,
    },
    int_size_of_ref,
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
            |p| {
                use ir::Primitive as P;
                match p {
                    P::I1 | P::I8 | P::U8 | P::I16 | P::U16 | P::I32 | P::U32 => RegClass::GP32,
                    P::I64 | P::U64 | P::Ptr => RegClass::GP64,
                    P::F32 | P::F64 | P::I128 | P::U128 => todo!(),
                }
            },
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
                ir.replace(env, r, arm.movz_32(reg, 0, x as i8 as u32));
            }
            Size::S16 => {
                let reg = ctx.regs.get_one(r);
                ir.replace(env, r, arm.movz_32(reg, 0, x as i16 as u32));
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
        // TODO: different integer widths
        arm.sub_e32(ctx.regs.get_one(r), WZR, ctx.regs.get_one(a))
    };
    (%r = arith.Not a) => {
        arm.subs_i32(WZR, ctx.regs.get_one(a), 1);
        arm.csinc_32(ctx.regs.get_one(r), WZR, WZR, Cond::NE as u32)
    };
    (%r = arith.Add a b) => {
        // TODO: different integer widths
        arm.add_r32(ctx.regs.get_one(r), ctx.regs.get_one(a), ctx.regs.get_one(b))
    };
    (%r = arith.Sub a b) => {
        // TODO: different integer widths
        arm.sub_e32(ctx.regs.get_one(r), ctx.regs.get_one(a), ctx.regs.get_one(b))
    };
    (%r = arith.Mul a b) => {
        // TODO: different integer widths
        arm.madd_32(ctx.regs.get_one(r), ctx.regs.get_one(a), ctx.regs.get_one(b), WZR)
    };
    (%r = arith.LT a b) => {
        // TODO: different integer widths
        ir.add_before(env, r, arm.subs_r32(WZR, ctx.regs.get_one(a), ctx.regs.get_one(b)));
        arm.csinc_32(ctx.regs.get_one(r), WZR, WZR, Cond::LT as u32)
    };
    (%r = mem.Load ptr) => {
        ctx.load_store(ir, env, types, Insert::Before(r), true, arm, r, ptr);
        Rewrite::Rename(Ref::UNIT)
    };
    (%r = mem.Store ptr value) => {
        ctx.load_store(ir, env, types, Insert::Before(r), false, arm, value, ptr);
        Rewrite::Rename(Ref::UNIT)

    };
    (%r = mem.Global (global id)) => arm.global_addr(ctx.regs.get_one(r), id);
    (%r = tuple.MemberValue _ _) => Rewrite::Rename(Ref::UNIT);
    (%r = tuple.InsertMember _ _ _) => Rewrite::Rename(Ref::UNIT);
    (%r = cf.Goto (@b b_args)) => {
        let b_args = b_args.to_vec();
        create_args_copy(ctx, env, r, arm, ir, types, b, &b_args);
        arm.b(b)
    };
    (%r = cf.Branch cond (@b1 b1_args) (@b2 b2_args)) => {
        if let Some(b) = cond.into_bool() {
            let (target, args) = if b {
                (b1, b1_args.to_vec())
            } else {
                (b2, b2_args.to_vec())
            };
            create_args_copy(ctx, env, r, arm, ir, types, target, &args);
            arm.b(target)
        } else {
            let b1_args = b1_args.to_vec();
            let b2_args = b2_args.to_vec();
            let cond = ctx.regs.get_one(cond);
            ir.add_before(env, r, arm.subs_i32(WZR, cond, 0));
            create_args_copy(ctx, env, r, arm, ir, types, b1, &b1_args);
            ir.add_before(env, r, arm.bcond(b1, Cond::NE as u32));
            create_args_copy(ctx, env, r, arm, ir, types, b2, &b2_args);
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

impl<'a> IselCtx<'a, Arm> {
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
}

fn create_args_copy(
    ctx: &mut IselCtx<Arm>,
    env: &Environment,
    before: Ref,
    arm: ModuleOf<Arm>,
    ir: &mut IrModify,
    types: &Types,
    target: BlockId,
    args: &[Ref],
) {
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
