/* Linker test fixture: imports `mul_fwd` from fwd.dll, which forwards it to b.dll's `mul`. */
__declspec(dllimport) int mul_fwd(int, int);
int __stdcall DllMain(void *h, unsigned reason, void *p) { (void)h; (void)reason; (void)p; return 1; }
__declspec(dllexport) int call_fwd(int x, int y) { return mul_fwd(x, y); }
