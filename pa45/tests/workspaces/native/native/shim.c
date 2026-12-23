int shim_triple(int value) { return 3 * value; }

/* The runner needs this archive member for shim_triple. A discarded
   function in the same member must not require its own dependencies. */
extern int missing_helper(void);
int unused_api(void) { return missing_helper(); }
