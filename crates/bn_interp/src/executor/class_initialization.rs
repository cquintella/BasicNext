//! Class initialisation on first use.

#![allow(clippy::wildcard_imports, clippy::too_many_lines)]
use super::*;

impl Executor<'_, '_> {
    pub(crate) fn ensure_class(&mut self, class: &str, span: Span) -> Result<(), Diagnostic> {
        match self.class_init.get(class).copied() {
            Some(ClassInit::Ready) => return Ok(()),
            Some(ClassInit::Running) => {
                return Err(runtime_error(
                    bn_diag::DiagId::STATIC_INITIALIZATION_CYCLE,
                    bn_diag::trap_texts::static_initialization_reentered(class),
                    span,
                ));
            }
            None => {}
        }
        self.class_init
            .insert(class.to_string(), ClassInit::Running);
        if let Some(index) = self.module.functions.iter().position(|function| {
            function.kind == bn_ir::FunctionKind::Init && function.owner.as_deref() == Some(class)
        }) {
            let function = &self.module.functions[index];
            match self.function(function, Vec::new())? {
                Flow::Stop(code) => self.stop_code = Some(code),
                Flow::Return(_) => {}
            }
        }
        self.class_init.insert(class.to_string(), ClassInit::Ready);
        Ok(())
    }
}
