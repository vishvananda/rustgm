typedef unsigned __int128 word;
extern signed char constant_byte(void), byte(signed char, unsigned);
extern word constant_wide(void), wide(unsigned);

int main(void) {
    const word high = ((word)1 << 127) | 1;
    if (constant_byte() != -64 || constant_wide() != high) return 1;
    if (byte(-127, 9) != -64 || byte(-127, 0) != -127 || byte(-127, 8) != -127) return 2;
    if (wide(128) != 3 || wide(257) != 6 || wide(127) != high || wide(~0u) != high) return 3;
    return 0;
}
