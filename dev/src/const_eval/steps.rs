//! One actual statement completes before its cleanup timeline cursor advances.
use super::{
    Action, Constant, Failure, Frame, LocalKind, Machine, Progress, ReadOperation, ReturnTo,
    code::Code,
};
impl Machine<'_, '_> {
    pub(super) fn bind_frame_arguments(
        &mut self,
        frame: &mut Frame,
        code: &Code,
        arguments: &[Constant],
    ) -> Result<(), Failure> {
        let mut parameters = 0;
        for (local, declaration) in code.locals.iter().enumerate() {
            if let LocalKind::Parameter(ordinal) = declaration.kind {
                let value = arguments
                    .get(ordinal as usize)
                    .copied()
                    .ok_or("constant call has missing argument")?;
                frame.locals[local] =
                    Some(self.allocate(&mut frame.allocations, Some(value), declaration.ty)?);
                parameters += 1;
            }
        }
        if parameters != arguments.len() {
            return Err("constant call argument arity mismatch".into());
        }
        Ok(())
    }

    pub(super) fn resume_frame(&mut self, frame: Frame) -> Result<Option<Frame>, Failure> {
        self.validate_const_resume(&frame)?;
        self.context = frame.context;
        self.read_operation = Some(ReadOperation {
            frame: frame.instance,
            position: frame.next,
        });
        if frame
            .cleanup
            .as_ref()
            .is_some_and(|state| state.explicit.is_some())
        {
            self.run_explicit_drop(frame)?;
            Ok(None)
        } else if frame.operand_cursor == u32::MAX {
            Ok(Some(frame))
        } else {
            self.prepare_operands(frame)
        }
    }

    pub(super) fn enter_successor(
        &mut self,
        mut frame: Frame,
        body: &super::code::Code,
        successor: crate::body::ir::BlockId,
    ) -> Result<(), Failure> {
        frame.block = successor;
        frame.reset_cleanup_event();
        frame.next = body
            .blocks
            .get(successor.0 as usize)
            .ok_or("invalid constant successor")?
            .start;
        self.frames.push(frame);
        Ok(())
    }

    pub(super) fn run_statement(
        &mut self,
        mut frame: Frame,
        action: Action,
        cleanup: bool,
    ) -> Result<Option<Progress>, Failure> {
        frame.next += 1;
        let call = self.statement(&mut frame, action)?;
        if let Some(requirement) = self.waiting.take() {
            frame.next -= 1;
            self.frames.push(frame);
            if self.initialize_storage(requirement)? {
                return Ok(None);
            }
            return Ok(Some(Progress::Prepare(requirement)));
        }
        if cleanup {
            self.finish_cleanup_statement(&mut frame)?;
        }
        self.frames.push(frame);
        if let Some((target, arguments, destination)) = call {
            self.push(target, &arguments, ReturnTo::Value(destination))?;
        }
        Ok(None)
    }
}
