use serde::{Deserialize, Serialize};

macro_rules! primitives {
    ($($variant:ident => $name:literal),* $(,)?) => {
        /// The operations every backend implements itself: the closed list a
        /// backend matches exhaustively, so that adding one is a compile error
        /// in every backend that lacks it.
        ///
        /// What each does is stated where its signature is registered
        /// (`Module::register_core_builtins`).
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum Primitive {
            $($variant),*
        }

        impl Primitive {
            pub const ALL: &'static [Primitive] = &[$(Primitive::$variant),*];

            /// The name of the function that declares this primitive.
            pub fn name(self) -> &'static str {
                match self {
                    $(Primitive::$variant => $name),*
                }
            }

            /// The primitive a declaring function's name stands for.
            pub fn from_name(name: &str) -> Option<Self> {
                match name {
                    $($name => Some(Primitive::$variant),)*
                    _ => None,
                }
            }
        }
    };
}

primitives! {
    AddF64 => "add_f64",
    SubF64 => "sub_f64",
    MulF64 => "mul_f64",
    DivF64 => "div_f64",
    RemF64 => "rem_f64",
    AddI32 => "add_i32",
    SubI32 => "sub_i32",
    MulI32 => "mul_i32",
    ConcatStr => "concat_str",
    NegF64 => "neg_f64",
    NotBool => "not_bool",
    AndBool => "and_bool",
    OrBool => "or_bool",
    BitandI32 => "bitand_i32",
    BitorI32 => "bitor_i32",
    BitxorI32 => "bitxor_i32",
    ShlI32 => "shl_i32",
    ShrI32 => "shr_i32",
    LshrI32 => "lshr_i32",
    BitnotI32 => "bitnot_i32",
    BitandI64 => "bitand_i64",
    BitorI64 => "bitor_i64",
    BitxorI64 => "bitxor_i64",
    ShlI64 => "shl_i64",
    BitnotI64 => "bitnot_i64",
    ShrI64 => "shr_i64",
    AddI64 => "add_i64",
    SubI64 => "sub_i64",
    MulI64 => "mul_i64",
    DivI64 => "div_i64",
    TruncF64I64 => "trunc_f64_i64",
    StringLengthStr => "string_length_str",
    StringCodeUnitAtStr => "string_code_unit_at_str",
    StringSliceStr => "string_slice_str",
    StringCharacterCountStr => "string_character_count_str",
    StringCharacterSliceStr => "string_character_slice_str",
    StringCodePointAtStr => "string_code_point_at_str",
    StringFromCodePointI32 => "string_from_code_point_i32",
    StringIndexOfStr => "string_index_of_str",
    RoundF64F32 => "round_f64_f32",
    FormatFF64 => "format_f_f64",
    FormatEF64 => "format_e_f64",
    ParseF64Str => "parse_f64_str",
    SinF64 => "sin_f64",
    CosF64 => "cos_f64",
    TanF64 => "tan_f64",
    AsinF64 => "asin_f64",
    AcosF64 => "acos_f64",
    AtanF64 => "atan_f64",
    SqrtF64 => "sqrt_f64",
    ExpF64 => "exp_f64",
    LnF64 => "ln_f64",
    Log2F64 => "log2_f64",
    Log10F64 => "log10_f64",
    AbsF64 => "abs_f64",
    FloorF64 => "floor_f64",
    CeilF64 => "ceil_f64",
    TruncF64 => "trunc_f64",
    SignF64 => "sign_f64",
    Atan2F64 => "atan2_f64",
    PowF64 => "pow_f64",
    HypotF64 => "hypot_f64",
    MinF64 => "min_f64",
    MaxF64 => "max_f64",
    StringSplitStr => "string_split_str",
    ArrayLengthArr => "array_length_arr",
    ArrayContainsArr => "array_contains_arr",
    StringJoinArr => "string_join_arr",
    Select => "select",
    CmpEq => "cmp_eq",
    CmpNe => "cmp_ne",
    CmpLt => "cmp_lt",
    CmpLe => "cmp_le",
    CmpGe => "cmp_ge",
    CmpGt => "cmp_gt",
}
