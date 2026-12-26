use std::rc::Rc;

pub async fn ready_val(x: u32) -> u32 {
    x + 1
}

pub async fn non_send_val() -> u32 {
    let rc = Rc::new(1u32);
    let v = ready_val(1).await;
    v + *rc
}
