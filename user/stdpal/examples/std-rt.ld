/* Overlay for a program with an ordinary `fn main`, such as std-rt. As with
 * std-linked.ld, the package's user.ld supplies the section layout. This later
 * ENTRY command roots the image at the entry point that `std` itself has
 * (patch 0017): it calls the compiler's `main`, which goes through `lang_start`.
 */
ENTRY(reemplazo_start)
