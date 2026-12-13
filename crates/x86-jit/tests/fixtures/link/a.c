/* Linker test fixture: imports code and data from b.dll and a hosted function from host.dll. */
__declspec(dllimport) int mul(int, int);
__declspec(dllimport) void log_attach(int);
__declspec(dllimport) int counter;
__declspec(dllimport) int ghost(void);
__declspec(dllimport) int hostfn(int);

int __stdcall DllMain(void *h, unsigned reason, void *p) {
    (void)h; (void)p;
    if (reason == 1) log_attach('A');
    return 1;
}
__declspec(dllexport) int add_mul(int x, int y) { return mul(x, y) + x + y; }
__declspec(dllexport) int read_counter(void) { return counter; }
__declspec(dllexport) int call_ghost(void) { return ghost(); }
__declspec(dllexport) int call_host(int x) { return hostfn(x) + 1; }
