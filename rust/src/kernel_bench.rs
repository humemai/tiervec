//! What `examples/int_kernel.rs` measures (feature `kernel-bench`, issue #752): the float kernel of SQ8 codes beside the candidate forms of
//! the integer dot.

use crate::intq8::IntQuery;
pub use crate::intq8::forms::{FORMS, available, set_forms};
use crate::kernel::{Kernel, SumOrder};

/// a query as a form takes it
pub struct Query {
    float: Vec<f32>,
    int: Option<IntQuery>,
    kernel: Kernel,
}

impl Query {
    /// `form` is an index into `FORMS` that `available` accepts
    pub fn new(q: &[f32], form: usize) -> Query {
        assert!(form < FORMS.len() && available(form), "no form {form}");
        Query {
            float: q.to_vec(),
            int: IntQuery::in_form(q, form as u8),
            kernel: Kernel::of(SumOrder::jvm_default()),
        }
    }

    pub fn dot(&self, row: &[i8]) -> f32 {
        match &self.int {
            Some(int) => int.dot(row),
            None => (self.kernel.dot_q8)(&self.float, row),
        }
    }

    pub fn dot4(&self, rows: [&[i8]; 4]) -> [f32; 4] {
        match &self.int {
            Some(int) => int.dot4(rows),
            None => (self.kernel.dot_q8_4)(&self.float, rows),
        }
    }
}
