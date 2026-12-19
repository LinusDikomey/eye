use std::convert::Infallible;

use ir::{
    BlockGraph, Environment, FunctionIr, MCReg, ModuleOf, Primitive, Ref, Type, TypeId, Types,
    dialect::{Mem, Tuple},
    mc::{BackendState, Mc, Register},
    modify::IrModify,
    slots::{self, Slots},
};

pub mod arm;
pub mod x86;

fn prepare_isel<R: Register>(
    env: &Environment,
    block_graph: &BlockGraph<FunctionIr>,
    regs: &mut Slots<MCReg>,
    ir: &mut IrModify,
    types: &Types,
    state: &mut BackendState,
    mem: ModuleOf<Mem>,
    mc: ModuleOf<Mc>,
    tuple: ModuleOf<Tuple>,
    reg_class_for: impl Fn(Primitive) -> R::Class,
) {
    for &block in block_graph.postorder().iter().rev() {
        for r in ir
            .get_block_args(block)
            .iter()
            .chain(ir.get_original_block_refs(block).iter())
        {
            // allocate stack for Decls
            if let Some(inst) = ir.get_inst(r).as_module(mem)
                && inst.op() == Mem::Decl
            {
                let decl_ty: TypeId = ir.typed_args(&inst);
                let layout = ir::type_layout(types[decl_ty], types, env.primitives());
                let slot = state.new_stack_slot(layout);
                let reg = regs.get_one_mut(r);
                *reg = ir.new_reg::<R>(reg_class_for(Primitive::Ptr));
                ir.replace(env, r, mc.StackValue(*reg, slot.into_inner(), TypeId::PTR));
            } else if let Some(inst) = ir.get_inst(r).as_module(tuple) {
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
                    regs[0] = ir.new_reg::<R>(reg_class_for(p));
                    Ok(())
                },
            );
        }
    }
}
