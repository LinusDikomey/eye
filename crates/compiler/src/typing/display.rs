use std::fmt;

use color_format::cwrite;

use crate::{
    Compiler,
    compiler::Generics,
    typing::{TypeInfo, TypeTable},
};

pub struct TypeDisplay<'a> {
    pub ty: TypeInfo,
    pub table: &'a TypeTable,
    pub compiler: &'a Compiler,
    pub generics: &'a Generics,
}
impl<'a> fmt::Display for TypeDisplay<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let mut s = String::new();
        self.table
            .type_to_string_inner(self.compiler, self.generics, self.ty, &mut s);
        cwrite!(f, "#m<{s}>")
    }
}

pub struct BoundDisplay<'a> {
    pub bound: crate::typing::Bound,
    pub table: &'a TypeTable,
    pub compiler: &'a Compiler,
    pub generics: &'a Generics,
}
impl<'a> fmt::Display for BoundDisplay<'a> {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let t = self.bound.trait_id;
        let name = self.compiler.get_trait_name(t.0, t.1);
        write!(f, "{name}")?;
        if !self.bound.generics.is_empty() {
            write!(f, "[")?;
            for (i, ty) in self.bound.generics.iter().enumerate() {
                if i != 0 {
                    write!(f, ", ")?;
                }
                write!(
                    f,
                    "{}",
                    self.table.display(self.compiler, self.generics, ty)
                )?;
            }
            write!(f, "]")?;
        }
        Ok(())
    }
}
