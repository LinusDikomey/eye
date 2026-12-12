use ir::{Ref, Refs};

use crate::{
    callconv::CallConv,
    compiler::{Dialects, Instance, builtins},
    crash_point,
    hir::{Node, NodeId, NodeIds, Var},
    irgen::{self, Ctx, NoReturn, Result, ValueOrPlace, build_crash_point, lower, types},
    types::TypeFull,
    typing::{LocalTypeId, LocalTypeIds},
};

pub fn gen_call(
    ctx: &mut Ctx,
    function: NodeId,
    args: NodeIds,
    arg_types: LocalTypeIds,
    return_ty: LocalTypeId,
    noreturn: bool,
) -> Result<ValueOrPlace> {
    let Dialects { mem, cf, .. } = ctx.dialects;

    let return_ty = ctx.get_hir_type(return_ty)?;
    let res = if let Node::FunctionItem {
        function: (module, id),
        generics: call_generics,
        ty: _,
    } = ctx.hir[function]
    {
        let signature = ctx.compiler.get_signature(module, id);
        let callconv = signature.callconv;
        if (module, id) == builtins::get_intrinsic(ctx.compiler) {
            let arg_refs = args
                .iter()
                .skip(1)
                .map(|arg| lower(ctx, arg))
                .collect::<Result<Vec<_>>>()?;
            let Node::StringLiteral(intrinsic) = &ctx.hir[args.iter().next().unwrap()] else {
                panic!("expected string literal passed to intrinsic call");
            };
            return irgen::intrinsics::call_intrinsic(ctx, intrinsic, &arg_refs, return_ty);
        }

        // PERF: make it possible to write refs directly into the ir to avoid collecting here
        // or reuse the buffer across invocations
        let mut arg_refs = Vec::new();

        let sret = ir::abi::is_returned_via_sret(
            &ctx.compiler.target,
            &ctx.builder.types,
            ctx.builder.env.primitives(),
            return_ty,
        )
        .then(|| {
            let return_ty_id = ctx.builder.types.add(return_ty);
            let sret_decl = ctx.builder.append(mem.Decl(return_ty_id, ctx.ptr_ty));
            arg_refs.push(sret_decl);
            sret_decl
        });

        gen_args(ctx, &mut arg_refs, args, arg_types, callconv)?;
        let call_generics = call_generics
            .iter()
            .map(|generic| {
                ctx.compiler
                    .types
                    .instantiate(ctx.hir[generic], ctx.generics)
            })
            .collect();
        let Some(func) = ctx.get_ir_id(module, id, call_generics) else {
            crash_point!(ctx)
        };
        let return_ty = ctx.builder.types.add(return_ty);
        let return_ty_or_sret = if sret.is_some() {
            ir::TypeId::PTR
        } else {
            return_ty
        };
        let return_val = ctx.builder.append((func, arg_refs, return_ty_or_sret));
        if let Some(ptr) = sret {
            ctx.builder.append(mem.Load(ptr, return_ty))
        } else {
            return_val
        }
    } else {
        // fn pointers currently can't have different calling conventions
        let callconv = CallConv::Eye;
        debug_assert_eq!(args.count, arg_types.count);
        let func = lower(ctx, function)?;
        let call_ptr = ir::FunctionId {
            module: mem.id(),
            function: ir::dialect::Mem::CallPtr.id(),
        };
        // PERF: reuse allocation in the future?
        let mut call_ptr_args = Vec::with_capacity(args.count as usize + 1);
        call_ptr_args.push(func);
        gen_args(ctx, &mut call_ptr_args, args, arg_types, callconv)?;
        let return_ty = ctx.builder.types.add(return_ty);
        ctx.builder.append((call_ptr, call_ptr_args, return_ty))
    };
    if noreturn {
        let ret = ctx.builder.append_undef(ctx.return_ty);
        ctx.builder.append(cf.Ret(ret));
        Err(NoReturn)
    } else {
        Ok(ValueOrPlace::Value(res))
    }
}

pub fn gen_args(
    ctx: &mut Ctx,
    ir_args: &mut Vec<Ref>,
    args: NodeIds,
    arg_types: LocalTypeIds,
    callconv: CallConv,
) -> Result<()> {
    let pass_arg = |_ctx: &mut Ctx, ir_args: &mut Vec<Ref>, value: Ref| {
        // if memory parameter passing ever gets moved to the frontend, it can easily
        // be implemented here
        ir_args.push(value);
    };
    match callconv {
        CallConv::Eye => {
            ir_args.reserve(args.count as usize);
            for arg in args.iter() {
                let arg_ref = lower(ctx, arg)?;
                pass_arg(ctx, ir_args, arg_ref);
            }
        }
        CallConv::FnTrait => {
            debug_assert_eq!(args.count, 2);
            let first = lower(ctx, args.nth(0).unwrap())?;
            // unit self argument is always skipped in fn_trait callconv
            if first != Ref::UNIT {
                pass_arg(ctx, ir_args, first);
            }
            let TypeFull::Tuple {
                members: args_tuple_types,
                named_members: &[],
            } = ctx.compiler.types.lookup(
                ctx.compiler
                    .types
                    .instantiate(ctx.hir[arg_types.nth(1).unwrap()], ctx.generics),
            )
            else {
                unreachable!()
            };
            let args_tuple = lower(ctx, args.nth(1).unwrap())?;
            ir_args.reserve(args_tuple_types.len());
            let args_tuple_types = types::get_multiple(
                ctx.compiler,
                ctx.builder.env,
                &mut ctx.builder.types,
                args_tuple_types.iter().copied(),
                Instance::EMPTY, // already instantiated the generics
            )
            .ok_or_else(|| {
                build_crash_point(ctx);
                NoReturn
            })?;
            for (ty, i) in args_tuple_types.iter().zip(0..) {
                let arg = ctx
                    .builder
                    .append(ctx.dialects.tuple.MemberValue(args_tuple, i, ty));
                pass_arg(ctx, ir_args, arg);
            }
        }
    }
    Ok(())
}

pub fn assign_args_to_vars(ctx: &mut Ctx, mut params: Refs, callconv: CallConv) -> Result<()> {
    if ctx.sret_ptr.is_some() {
        // skip the sret param here
        params = params.skip(1);
    }
    match callconv {
        CallConv::Eye => {
            debug_assert_eq!(params.count(), ctx.hir.params.len() as _);
            for (param, &var) in params.iter().zip(&ctx.hir.params) {
                if matches!(ctx.hir.vars[var.idx()], Var::CapturesParam(_)) {
                    continue;
                }
                ctx.builder
                    .append(ctx.dialects.mem.Store(ctx.vars[var.idx()].0, param));
            }
        }
        CallConv::FnTrait => {
            debug_assert_eq!(ctx.hir.params.len(), 2);
            ctx.builder
                .append(ctx.dialects.mem.Store(ctx.vars[0].0, params.nth(0)));
            let args_tuple_ty = ctx.hir[ctx.hir.vars[ctx.hir.params[1].idx()].ty()];
            let TypeFull::Tuple {
                members,
                named_members: &[],
            } = ctx
                .compiler
                .types
                .lookup(ctx.compiler.types.instantiate(args_tuple_ty, ctx.generics))
            else {
                unreachable!()
            };
            let ir_members = types::get_multiple(
                ctx.compiler,
                ctx.builder.env,
                &mut ctx.builder.types,
                members.iter().copied(),
                Instance::EMPTY, // already instantiated the generics
            )
            .ok_or_else(|| {
                build_crash_point(ctx);
                NoReturn
            })?;
            assert_eq!(ir_members.count() + 1, params.count());
            let args_tuple_ir_ty = ctx.builder.types.add(ir::Type::Tuple(ir_members));
            let mut args_tuple = ctx.builder.append_undef(args_tuple_ir_ty);
            for (param, i) in params.iter().skip(1).zip(0..) {
                args_tuple = ctx.builder.append(ctx.dialects.tuple.InsertMember(
                    args_tuple,
                    i,
                    param,
                    args_tuple_ir_ty,
                ));
            }
            ctx.builder
                .append(ctx.dialects.mem.Store(ctx.vars[1].0, args_tuple));
        }
    }
    Ok(())
}
