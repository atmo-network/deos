#[link(name = "inputs", kind = "static")]
extern "C" {
    fn first_value() -> i32;
    fn second_value() -> i32;
}

pub fn selected() -> i32 {
    #[cfg(not(second))]
    unsafe { first_value() }
    #[cfg(second)]
    unsafe { second_value() }
}
