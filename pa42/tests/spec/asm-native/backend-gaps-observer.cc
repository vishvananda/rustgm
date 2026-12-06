#include <cassert>

using Wide32 = float __attribute__((vector_size(32)));

struct Thrown { int value; };
static int calls;
static int cleanups;

extern "C" Wide32 rustgm_wide(Wide32 value);
extern "C" void invoke_assembly(int which, int* result, int* effect);

extern "C" __attribute__((target("avx"))) Wide32 wide_peer(Wide32 value)
{
    return value + Wide32{1, 2, 3, 4, 5, 6, 7, 8};
}

static __attribute__((target("avx"))) void observe_avx()
{
    const auto actual = rustgm_wide(Wide32{1, 2, 3, 4, 5, 6, 7, 8});
    for (int lane = 0; lane < 8; ++lane)
        assert(actual[lane] == 2 * (lane + 1));
}

extern "C" int assembly_thrower(int which)
{
    ++calls;
    if (which)
        throw Thrown{42};
    return 17;
}

extern "C" void assembly_cleanup() noexcept
{
    ++cleanups;
}

extern "C" void rg_observe()
{
    if (__builtin_cpu_supports("avx"))
        observe_avx();

    int result = -1;
    int effect = -1;
    invoke_assembly(0, &result, &effect);
    assert(result == 17 && effect == 77 && calls == 1 && cleanups == 1);

    result = -1;
    effect = -1;
    bool caught = false;
    try
    {
        invoke_assembly(1, &result, &effect);
    }
    catch (const Thrown& value)
    {
        caught = value.value == 42;
    }
    assert(caught && result == -1 && effect == 77 && calls == 2 && cleanups == 2);
}
