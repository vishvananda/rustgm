// Generated: each trait names the previous one twice at distinct tuple
// arguments, so elaborating a `T12<u8>` premise visits 2^12 distinct
// supertrait applications. Each of the 160 functions elaborates its own
// premise, which no other function can reuse. Together they spend more trait
// work than one item's budget allows; each function alone stays far below it.
#![allow(dead_code)]
trait T0<X> {}
trait T1<X>: T0<(X, u8)> + T0<(X, u16)> {}
trait T2<X>: T1<(X, u8)> + T1<(X, u16)> {}
trait T3<X>: T2<(X, u8)> + T2<(X, u16)> {}
trait T4<X>: T3<(X, u8)> + T3<(X, u16)> {}
trait T5<X>: T4<(X, u8)> + T4<(X, u16)> {}
trait T6<X>: T5<(X, u8)> + T5<(X, u16)> {}
trait T7<X>: T6<(X, u8)> + T6<(X, u16)> {}
trait T8<X>: T7<(X, u8)> + T7<(X, u16)> {}
trait T9<X>: T8<(X, u8)> + T8<(X, u16)> {}
trait T10<X>: T9<(X, u8)> + T9<(X, u16)> {}
trait T11<X>: T10<(X, u8)> + T10<(X, u16)> {}
trait T12<X>: T11<(X, u8)> + T11<(X, u16)> {}
fn need<T: T12<u8>>() {}
fn item0<T: T12<u8>>() {
    need::<T>()
}
fn item1<T: T12<u8>>() {
    need::<T>()
}
fn item2<T: T12<u8>>() {
    need::<T>()
}
fn item3<T: T12<u8>>() {
    need::<T>()
}
fn item4<T: T12<u8>>() {
    need::<T>()
}
fn item5<T: T12<u8>>() {
    need::<T>()
}
fn item6<T: T12<u8>>() {
    need::<T>()
}
fn item7<T: T12<u8>>() {
    need::<T>()
}
fn item8<T: T12<u8>>() {
    need::<T>()
}
fn item9<T: T12<u8>>() {
    need::<T>()
}
fn item10<T: T12<u8>>() {
    need::<T>()
}
fn item11<T: T12<u8>>() {
    need::<T>()
}
fn item12<T: T12<u8>>() {
    need::<T>()
}
fn item13<T: T12<u8>>() {
    need::<T>()
}
fn item14<T: T12<u8>>() {
    need::<T>()
}
fn item15<T: T12<u8>>() {
    need::<T>()
}
fn item16<T: T12<u8>>() {
    need::<T>()
}
fn item17<T: T12<u8>>() {
    need::<T>()
}
fn item18<T: T12<u8>>() {
    need::<T>()
}
fn item19<T: T12<u8>>() {
    need::<T>()
}
fn item20<T: T12<u8>>() {
    need::<T>()
}
fn item21<T: T12<u8>>() {
    need::<T>()
}
fn item22<T: T12<u8>>() {
    need::<T>()
}
fn item23<T: T12<u8>>() {
    need::<T>()
}
fn item24<T: T12<u8>>() {
    need::<T>()
}
fn item25<T: T12<u8>>() {
    need::<T>()
}
fn item26<T: T12<u8>>() {
    need::<T>()
}
fn item27<T: T12<u8>>() {
    need::<T>()
}
fn item28<T: T12<u8>>() {
    need::<T>()
}
fn item29<T: T12<u8>>() {
    need::<T>()
}
fn item30<T: T12<u8>>() {
    need::<T>()
}
fn item31<T: T12<u8>>() {
    need::<T>()
}
fn item32<T: T12<u8>>() {
    need::<T>()
}
fn item33<T: T12<u8>>() {
    need::<T>()
}
fn item34<T: T12<u8>>() {
    need::<T>()
}
fn item35<T: T12<u8>>() {
    need::<T>()
}
fn item36<T: T12<u8>>() {
    need::<T>()
}
fn item37<T: T12<u8>>() {
    need::<T>()
}
fn item38<T: T12<u8>>() {
    need::<T>()
}
fn item39<T: T12<u8>>() {
    need::<T>()
}
fn item40<T: T12<u8>>() {
    need::<T>()
}
fn item41<T: T12<u8>>() {
    need::<T>()
}
fn item42<T: T12<u8>>() {
    need::<T>()
}
fn item43<T: T12<u8>>() {
    need::<T>()
}
fn item44<T: T12<u8>>() {
    need::<T>()
}
fn item45<T: T12<u8>>() {
    need::<T>()
}
fn item46<T: T12<u8>>() {
    need::<T>()
}
fn item47<T: T12<u8>>() {
    need::<T>()
}
fn item48<T: T12<u8>>() {
    need::<T>()
}
fn item49<T: T12<u8>>() {
    need::<T>()
}
fn item50<T: T12<u8>>() {
    need::<T>()
}
fn item51<T: T12<u8>>() {
    need::<T>()
}
fn item52<T: T12<u8>>() {
    need::<T>()
}
fn item53<T: T12<u8>>() {
    need::<T>()
}
fn item54<T: T12<u8>>() {
    need::<T>()
}
fn item55<T: T12<u8>>() {
    need::<T>()
}
fn item56<T: T12<u8>>() {
    need::<T>()
}
fn item57<T: T12<u8>>() {
    need::<T>()
}
fn item58<T: T12<u8>>() {
    need::<T>()
}
fn item59<T: T12<u8>>() {
    need::<T>()
}
fn item60<T: T12<u8>>() {
    need::<T>()
}
fn item61<T: T12<u8>>() {
    need::<T>()
}
fn item62<T: T12<u8>>() {
    need::<T>()
}
fn item63<T: T12<u8>>() {
    need::<T>()
}
fn item64<T: T12<u8>>() {
    need::<T>()
}
fn item65<T: T12<u8>>() {
    need::<T>()
}
fn item66<T: T12<u8>>() {
    need::<T>()
}
fn item67<T: T12<u8>>() {
    need::<T>()
}
fn item68<T: T12<u8>>() {
    need::<T>()
}
fn item69<T: T12<u8>>() {
    need::<T>()
}
fn item70<T: T12<u8>>() {
    need::<T>()
}
fn item71<T: T12<u8>>() {
    need::<T>()
}
fn item72<T: T12<u8>>() {
    need::<T>()
}
fn item73<T: T12<u8>>() {
    need::<T>()
}
fn item74<T: T12<u8>>() {
    need::<T>()
}
fn item75<T: T12<u8>>() {
    need::<T>()
}
fn item76<T: T12<u8>>() {
    need::<T>()
}
fn item77<T: T12<u8>>() {
    need::<T>()
}
fn item78<T: T12<u8>>() {
    need::<T>()
}
fn item79<T: T12<u8>>() {
    need::<T>()
}
fn item80<T: T12<u8>>() {
    need::<T>()
}
fn item81<T: T12<u8>>() {
    need::<T>()
}
fn item82<T: T12<u8>>() {
    need::<T>()
}
fn item83<T: T12<u8>>() {
    need::<T>()
}
fn item84<T: T12<u8>>() {
    need::<T>()
}
fn item85<T: T12<u8>>() {
    need::<T>()
}
fn item86<T: T12<u8>>() {
    need::<T>()
}
fn item87<T: T12<u8>>() {
    need::<T>()
}
fn item88<T: T12<u8>>() {
    need::<T>()
}
fn item89<T: T12<u8>>() {
    need::<T>()
}
fn item90<T: T12<u8>>() {
    need::<T>()
}
fn item91<T: T12<u8>>() {
    need::<T>()
}
fn item92<T: T12<u8>>() {
    need::<T>()
}
fn item93<T: T12<u8>>() {
    need::<T>()
}
fn item94<T: T12<u8>>() {
    need::<T>()
}
fn item95<T: T12<u8>>() {
    need::<T>()
}
fn item96<T: T12<u8>>() {
    need::<T>()
}
fn item97<T: T12<u8>>() {
    need::<T>()
}
fn item98<T: T12<u8>>() {
    need::<T>()
}
fn item99<T: T12<u8>>() {
    need::<T>()
}
fn item100<T: T12<u8>>() {
    need::<T>()
}
fn item101<T: T12<u8>>() {
    need::<T>()
}
fn item102<T: T12<u8>>() {
    need::<T>()
}
fn item103<T: T12<u8>>() {
    need::<T>()
}
fn item104<T: T12<u8>>() {
    need::<T>()
}
fn item105<T: T12<u8>>() {
    need::<T>()
}
fn item106<T: T12<u8>>() {
    need::<T>()
}
fn item107<T: T12<u8>>() {
    need::<T>()
}
fn item108<T: T12<u8>>() {
    need::<T>()
}
fn item109<T: T12<u8>>() {
    need::<T>()
}
fn item110<T: T12<u8>>() {
    need::<T>()
}
fn item111<T: T12<u8>>() {
    need::<T>()
}
fn item112<T: T12<u8>>() {
    need::<T>()
}
fn item113<T: T12<u8>>() {
    need::<T>()
}
fn item114<T: T12<u8>>() {
    need::<T>()
}
fn item115<T: T12<u8>>() {
    need::<T>()
}
fn item116<T: T12<u8>>() {
    need::<T>()
}
fn item117<T: T12<u8>>() {
    need::<T>()
}
fn item118<T: T12<u8>>() {
    need::<T>()
}
fn item119<T: T12<u8>>() {
    need::<T>()
}
fn item120<T: T12<u8>>() {
    need::<T>()
}
fn item121<T: T12<u8>>() {
    need::<T>()
}
fn item122<T: T12<u8>>() {
    need::<T>()
}
fn item123<T: T12<u8>>() {
    need::<T>()
}
fn item124<T: T12<u8>>() {
    need::<T>()
}
fn item125<T: T12<u8>>() {
    need::<T>()
}
fn item126<T: T12<u8>>() {
    need::<T>()
}
fn item127<T: T12<u8>>() {
    need::<T>()
}
fn item128<T: T12<u8>>() {
    need::<T>()
}
fn item129<T: T12<u8>>() {
    need::<T>()
}
fn item130<T: T12<u8>>() {
    need::<T>()
}
fn item131<T: T12<u8>>() {
    need::<T>()
}
fn item132<T: T12<u8>>() {
    need::<T>()
}
fn item133<T: T12<u8>>() {
    need::<T>()
}
fn item134<T: T12<u8>>() {
    need::<T>()
}
fn item135<T: T12<u8>>() {
    need::<T>()
}
fn item136<T: T12<u8>>() {
    need::<T>()
}
fn item137<T: T12<u8>>() {
    need::<T>()
}
fn item138<T: T12<u8>>() {
    need::<T>()
}
fn item139<T: T12<u8>>() {
    need::<T>()
}
fn item140<T: T12<u8>>() {
    need::<T>()
}
fn item141<T: T12<u8>>() {
    need::<T>()
}
fn item142<T: T12<u8>>() {
    need::<T>()
}
fn item143<T: T12<u8>>() {
    need::<T>()
}
fn item144<T: T12<u8>>() {
    need::<T>()
}
fn item145<T: T12<u8>>() {
    need::<T>()
}
fn item146<T: T12<u8>>() {
    need::<T>()
}
fn item147<T: T12<u8>>() {
    need::<T>()
}
fn item148<T: T12<u8>>() {
    need::<T>()
}
fn item149<T: T12<u8>>() {
    need::<T>()
}
fn item150<T: T12<u8>>() {
    need::<T>()
}
fn item151<T: T12<u8>>() {
    need::<T>()
}
fn item152<T: T12<u8>>() {
    need::<T>()
}
fn item153<T: T12<u8>>() {
    need::<T>()
}
fn item154<T: T12<u8>>() {
    need::<T>()
}
fn item155<T: T12<u8>>() {
    need::<T>()
}
fn item156<T: T12<u8>>() {
    need::<T>()
}
fn item157<T: T12<u8>>() {
    need::<T>()
}
fn item158<T: T12<u8>>() {
    need::<T>()
}
fn item159<T: T12<u8>>() {
    need::<T>()
}
fn main() {}
