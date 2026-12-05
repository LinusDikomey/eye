use std::{
    ffi::{CStr, CString},
    path::Path,
};

use ir::{ModuleId, ModuleOf};
use llvm::{
    core::{self, LLVMModuleCreateWithNameInContext},
    prelude::{LLVMBool, LLVMContextRef, LLVMModuleRef},
    target_machine,
};
use llvm_sys as llvm;

mod emit;
mod translate;

pub use emit::list_targets;
use translate::Attribs;

#[derive(Debug)]
pub enum Error {
    InvalidTarget(String),
    InvalidOutFile,
    NulByte,
    EmitFailed(String),
}

pub struct Backend {
    context: LLVMContextRef,
    attribs: Attribs,
    intrinsics: Intrinsics,
    optimize: bool,
}

const NONE: *const i8 = c"".as_ptr().cast();
const FALSE: LLVMBool = 0;
const TRUE: LLVMBool = 1;

fn llvm_bool(b: bool) -> LLVMBool {
    if b { TRUE } else { FALSE }
}
impl Backend {
    pub fn new(optimize: bool) -> Self {
        let context = unsafe { llvm::core::LLVMContextCreate() };
        let attribs = Attribs::lookup();
        Self {
            context,
            attribs,
            intrinsics: Intrinsics::lookup(),
            optimize,
        }
    }

    pub fn emit_module(
        &self,
        env: &mut ir::Environment,
        module_id: ModuleId,
        target: Option<&CStr>,
        out_file: &Path,
    ) -> Result<(), Error> {
        let dialects = Dialects {
            arith: env.get_dialect_module(),
            tuple: env.get_dialect_module(),
            mem: env.get_dialect_module(),
            cf: env.get_dialect_module(),
        };

        let llvm_module: LLVMModuleRef =
            unsafe { LLVMModuleCreateWithNameInContext(c"main".as_ptr(), self.context) };
        let builder = unsafe { core::LLVMCreateBuilderInContext(self.context) };
        let module = env.get_module(module_id);
        let llvm_funcs = module
            .functions()
            .map(|func| unsafe {
                translate::add_function(self.context, llvm_module, func, &self.attribs)
            })
            .collect::<Result<Vec<_>, _>>()?;

        let globals: Vec<_> = module
            .globals()
            .map(|global| translate::add_global(self.context, llvm_module, global))
            .collect::<Result<_, _>>()?;

        for (func, (llvm_func, _)) in module.functions().zip(llvm_funcs.iter().copied()) {
            unsafe {
                translate::function(
                    env,
                    module_id,
                    self.context,
                    &dialects,
                    llvm_module,
                    &llvm_funcs,
                    &globals,
                    llvm_func,
                    builder,
                    func,
                    &self.intrinsics,
                )?
            };
        }

        tracing::debug!(target: "backend-ir",
            "\n---------- LLVM IR BEGIN ----------\n{}\n---------- LLVM IR END ------------",
            unsafe { CStr::from_ptr(core::LLVMPrintModuleToString(llvm_module)).to_string_lossy() }
        );

        #[cfg(debug_assertions)]
        {
            let mut msg = std::ptr::null_mut();
            let action = llvm::analysis::LLVMVerifierFailureAction::LLVMAbortProcessAction;
            let invalid =
                unsafe { llvm::analysis::LLVMVerifyModule(llvm_module, action, &mut msg) };
            if invalid == TRUE {
                let s = unsafe { CStr::from_ptr(msg) };
                eprintln!("Verification of LLVM module failed: {s:?}");
            }
        }

        let target_triple = target.map_or_else(
            || unsafe { target_machine::LLVMGetDefaultTargetTriple() as *const i8 },
            |target| target.as_ptr(),
        );
        let out_cstr = CString::new(out_file.as_os_str().as_encoded_bytes().to_vec())
            .map_err(|_| Error::InvalidOutFile)?;
        unsafe { emit::emit(llvm_module, target_triple, out_cstr.as_ptr(), self.optimize)? };

        Ok(())
    }
}

impl Default for Backend {
    fn default() -> Self {
        Self::new(false)
    }
}

struct Dialects {
    arith: ModuleOf<ir::dialect::Arith>,
    tuple: ModuleOf<ir::dialect::Tuple>,
    mem: ModuleOf<ir::dialect::Mem>,
    cf: ModuleOf<ir::dialect::Cf>,
}

struct Intrinsics {
    fshl: u32,
    fshr: u32,
}
impl Intrinsics {
    fn lookup() -> Self {
        let lookup =
            |s: &CStr| unsafe { core::LLVMLookupIntrinsicID(s.as_ptr(), s.to_bytes().len() as _) };
        Self {
            fshl: lookup(c"llvm.fshl"),
            fshr: lookup(c"llvm.fshr"),
        }
    }
}
