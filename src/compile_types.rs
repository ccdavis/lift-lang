// Type predicates used by both the JIT codegen and the runtime to decide
// which Lift types are heap-allocated and refcounted. Conversion of Lift
// DataType to Cranelift IR `Type` lives in `cranelift::types`
// (`data_type_to_cranelift_type`); the older free-standing version that
// used to live here was unused.

use crate::syntax::DataType;

/// Returns true if the type requires heap allocation
pub fn is_heap_type(data_type: &DataType) -> bool {
    matches!(
        data_type,
        DataType::Str
            | DataType::List { .. }
            | DataType::Map { .. }
            | DataType::Range { .. }
            | DataType::Set(_)
            | DataType::Enum(_)
            | DataType::Struct(_)
            | DataType::Fn { .. }
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_heap_types() {
        assert!(is_heap_type(&DataType::Str));
        assert!(is_heap_type(&DataType::Fn {
            params: vec![],
            return_type: Box::new(DataType::Int),
        }));
    }

    #[test]
    fn test_non_heap_types() {
        assert!(!is_heap_type(&DataType::Int));
        assert!(!is_heap_type(&DataType::Flt));
        assert!(!is_heap_type(&DataType::Bool));
    }
}
