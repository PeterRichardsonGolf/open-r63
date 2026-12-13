/* Linker test fixture: exports code and data. Built twice: b.dll, and b_v1.dll without ghost. */
__declspec(dllexport) int counter = 7;
__declspec(dllexport) char order_log[8];
__declspec(dllexport) int order_n;
__declspec(dllexport) void log_attach(int c) { order_log[order_n++] = (char)c; }
__declspec(dllexport) int mul(int x, int y) { return x * y; }
#ifndef NO_GHOST
__declspec(dllexport) int ghost(void) { return 99; }
#endif
int __stdcall DllMain(void *h, unsigned reason, void *p) {
    (void)h; (void)p;
    if (reason == 1) { log_attach('B'); counter += 1; }
    return 1;
}
