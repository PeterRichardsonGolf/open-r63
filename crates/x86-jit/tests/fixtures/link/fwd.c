/* Linker test fixture: a proxy whose exports are all forwarders to b.dll (fwd.def). */
int __stdcall DllMain(void *h, unsigned reason, void *p) { (void)h; (void)reason; (void)p; return 1; }
