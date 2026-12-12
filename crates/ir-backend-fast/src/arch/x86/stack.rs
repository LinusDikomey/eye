use std::fmt;

use ir::{
    ArgumentMut, BlockId, MCReg, ModuleOf, StackSlot,
    mc::{Abi, BackendState},
    modify::IrModify,
    pipeline::FunctionPass,
};

use crate::arch::x86::{Reg, X86};

pub struct StackFrameHandling {
    pub x86: ModuleOf<X86>,
    pub abi: &'static dyn Abi<X86>,
}
impl fmt::Debug for StackFrameHandling {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "x86::PrologueEpilogueInsertion")
    }
}
impl FunctionPass<BackendState> for StackFrameHandling {
    fn run(
        &self,
        env: &ir::Environment,
        _types: &ir::Types,
        ir: ir::FunctionIr,
        name: &str,
        state: &mut BackendState,
    ) -> (ir::FunctionIr, Option<ir::Types>) {
        // HACK: don't insert a prologue/epilogue for _start (used on linux only) since it's
        // supposed to be a naked function
        if name == "_start" {
            return (ir, None);
        };
        let mut ir = IrModify::new(ir);

        // TODO(cleanup): a bunch of code duplication with arm::stack
        let mut stack_size: u64 = state.call_size;
        let mut max_align = 1;
        let stack_offsets: Box<[_]> = state
            .stack_slots
            .iter()
            .map(|alloc| {
                max_align = max_align.max(alloc.layout.align.get());
                stack_size = stack_size.next_multiple_of(alloc.layout.size);
                let start = stack_size;
                stack_size += alloc.layout.size;
                start
            })
            .collect();

        let mut leaf = true;

        let used_regs = ir::mc::used_physical_registers::<Reg>(&ir, env);
        let to_save = used_regs & self.abi.callee_saved() & !(Reg::rsp.bit() | Reg::rbp.bit());
        let callee_saved_size = Reg::UNIQUE_BITS
            .iter()
            .filter(|reg| to_save & reg.bit() != super::isa::RegBits::default())
            .count() as u32
            * 8;
        let final_stack_size = (stack_size + u64::from(callee_saved_size)).next_multiple_of(16);

        let stack_args_offset = final_stack_size + 16; // stack storage + rbp + return addr

        for r in ir.refs() {
            if let Some(inst) = ir.get_inst(r).as_module(self.x86)
                && inst.op().is_call()
            {
                leaf = false;
            }
            for arg in ir.args_mut(r, env) {
                let ArgumentMut::MCRegOffset(_usage, imm, reg, offset) = arg else {
                    continue;
                };
                let Some(slot) = reg.stack_slot() else {
                    continue;
                };
                let slot_offset = if slot == StackSlot::STACK_ARGS_OFFSET {
                    stack_args_offset
                } else {
                    stack_offsets[slot.idx()]
                };

                let new_offset = i64::from(*offset).saturating_add(slot_offset as i64);
                let Some(new_fitting) = i32::try_from(new_offset)
                    .ok()
                    .and_then(|new| imm.fits(new).then_some(new))
                else {
                    todo!("handle large stack offsets not fitting into the immediate")
                };
                *reg = MCReg::from_phys(Reg::rsp);
                *offset = new_fitting;
            }
        }

        // TODO: use leaf function info to potentially allow using redzone/avoid full
        // prologue/epilogue setup
        _ = leaf;

        let start = ir.get_original_block_start(BlockId::ENTRY);
        let x86 = self.x86;

        ir.add_before(env, start, x86.push_r64(MCReg::from_phys(Reg::rbp)));
        ir.add_before(
            env,
            start,
            x86.mov_rr64(MCReg::from_phys(Reg::rbp), MCReg::from_phys(Reg::rsp)),
        );
        if stack_size > 0 {
            stack_size = final_stack_size - u64::from(callee_saved_size);
            ir.add_before(
                env,
                start,
                x86.sub_ri64(
                    MCReg::from_phys(Reg::rsp),
                    stack_size.try_into().expect("todo: large stack sizes"),
                ),
            );
        }

        for reg in Reg::UNIQUE_BITS {
            if to_save & reg.bit() != super::isa::RegBits::default() {
                ir.add_before(env, start, x86.push_r64(MCReg::from_phys(reg)));
            }
        }

        for r in ir.refs() {
            let inst = ir.get_inst(r);
            if inst
                .as_module(self.x86)
                .is_some_and(|inst| inst.op().is_ret())
            {
                // insert epilogue before return
                for reg in Reg::UNIQUE_BITS.into_iter().rev() {
                    if to_save & reg.bit() != super::isa::RegBits::default() {
                        ir.add_before(env, r, x86.pop_r64(MCReg::from_phys(reg)));
                    }
                }
                if stack_size != 0 {
                    ir.add_before(
                        env,
                        r,
                        x86.add_ri64(
                            MCReg::from_phys(Reg::rsp),
                            stack_size.try_into().expect("todo: large stack sizes"),
                        ),
                    );
                }
                ir.add_before(env, r, x86.pop_r64(MCReg::from_phys(Reg::rbp)));
            }
        }

        (ir.finish_and_compress(env), None)
    }
}
