#include <stddef.h>
#include <stdint.h>
#include <stdio.h>

typedef struct __attribute__((packed)) { uint32_t value; } Word;
typedef struct { uint8_t tag; Word word; } Misplaced;
typedef struct __attribute__((packed)) { uint8_t tag; uint64_t value; } Pair;
#pragma pack(push, 2)
typedef struct { uint16_t tag; uint32_t value; } Narrow;
#pragma pack(pop)
typedef struct { uint16_t prefix; Narrow inner; } Recovered;

_Static_assert(sizeof(Word) == 4 && _Alignof(Word) == 1, "word layout");
_Static_assert(sizeof(Misplaced) == 5 && offsetof(Misplaced, word) == 1, "nested placement");
_Static_assert(sizeof(Pair) == 9 && offsetof(Pair, value) == 1, "pair layout");
_Static_assert(sizeof(Narrow) == 6 && offsetof(Narrow, value) == 2, "two-byte packing");
_Static_assert(sizeof(Recovered) == 8 && offsetof(Recovered, inner) == 2, "recovered alignment");

extern Word rust_word(Word, uint32_t);
extern Misplaced rust_misplaced(Misplaced, uint32_t);
extern Pair rust_pair(Pair, uint64_t);
extern Narrow rust_narrow(Narrow, uint32_t);
extern Recovered rust_recovered(Recovered, uint32_t);

Word host_word(Word value, uint32_t delta) { value.value += delta; return value; }

Misplaced host_misplaced(Misplaced value, uint32_t delta) {
    value.tag += 1;
    value.word.value += delta;
    return value;
}

Pair host_pair(Pair value, uint64_t delta) {
    value.tag += 1;
    value.value += delta;
    return value;
}

Narrow host_narrow(Narrow value, uint32_t delta) {
    value.tag += 1;
    value.value += delta;
    return value;
}

Recovered host_recovered(Recovered value, uint32_t delta) {
    value.prefix += 1;
    value.inner.tag += 1;
    value.inner.value += delta;
    return value;
}

void print_values(uint32_t word, uint8_t tag, uint32_t misplaced, uint8_t pair_tag,
                  uint64_t pair, uint16_t narrow_tag, uint32_t narrow, uint16_t prefix,
                  uint16_t recovered_tag, uint32_t recovered) {
    printf("%u %u %u %u %llu %u %u %u %u %u\n", word, tag, misplaced, pair_tag,
           (unsigned long long)pair, narrow_tag, narrow, prefix, recovered_tag, recovered);
}

void check_exports(void) {
    Word word = rust_word((Word){111}, 3);
    Misplaced misplaced = rust_misplaced((Misplaced){12, {120}}, 5);
    Pair pair = rust_pair((Pair){13, 0x200000001ULL}, 9);
    Narrow narrow = rust_narrow((Narrow){1200, 130}, 7);
    Recovered recovered = rust_recovered((Recovered){1300, {1400, 140}}, 11);
    print_values(word.value, misplaced.tag, misplaced.word.value, pair.tag, pair.value,
                 narrow.tag, narrow.value, recovered.prefix, recovered.inner.tag,
                 recovered.inner.value);
}
