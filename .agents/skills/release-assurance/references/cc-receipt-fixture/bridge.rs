extern "C" {
    fn receipt_retained() -> i32;
    static receipt_bonus: i32;
}
pub fn sum() -> i32 {
    unsafe { receipt_retained() + receipt_bonus }
}
