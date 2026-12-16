use super::{LocalProjections, ProjectionProof, ProjectionScope, Region, Request, Shape, Types};

impl LocalProjections {
    pub(super) fn retain_lifetime_field_inputs(
        types: &Types,
        request: &Request,
        proof: &mut ProjectionProof,
    ) {
        let Some(original) = request
            .projected_source
            .filter(|_| matches!(request.scope, ProjectionScope::LifetimeField))
        else {
            return;
        };
        let Shape::Projection(_, subject, regions, _) = types.get(original) else {
            unreachable!()
        };
        let Shape::Reference(_, bound, _) = types.get(subject) else {
            unreachable!()
        };
        let Shape::Reference(_, opened, _) = types.get(proof.application.subject) else {
            unreachable!()
        };
        // The input opening supplies the caller equations. The header
        // matches its inputs to themselves before opening the impl.
        proof.equalities.retain(|&(left, right)| left != right);
        let start = proof.equalities.len();
        proof.equalities.push((opened, bound));
        let mut last = opened;
        for (&opened, &bound) in types
            .region_lists
            .get(proof.application.lifetimes)
            .iter()
            .zip(types.region_lists.get(regions))
        {
            // Fresh slots follow their first occurrence in the application.
            if let (Region::Pending(next), Region::Pending(previous)) = (opened, last)
                && next > previous
                && matches!(bound, Region::Bound { depth: 0, .. })
            {
                proof.equalities.push((opened, bound));
                last = opened;
            }
        }
        proof.equalities.rotate_left(start);
    }
}
