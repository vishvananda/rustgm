#include <cassert>
#include <cstdarg>

using Wide32 = float __attribute__((vector_size(32)));

struct alignas(32) Wrapped32 { Wide32 lanes; };
struct alignas(32) Tagged32 { Wide32 lanes; int tag; };
static_assert(sizeof(Wrapped32) == 32 && alignof(Wrapped32) == 32);
static_assert(sizeof(Tagged32) == 64 && alignof(Tagged32) == 32);

struct Thrown { int value; };
static int calls;
static int cleanups;

extern "C" Wide32 rustgm_wide(Wide32 value);
extern "C" Wrapped32 rustgm_wrapped(Wrapped32 value);
extern "C" Tagged32 rustgm_tagged(Tagged32 value);
using WideCallback = Wide32 (*)(
    int, double, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, int);
extern "C" Wide32 rustgm_exhaust_vector_registers(
    WideCallback, int, double, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, Wide32, int);
extern "C" void invoke_assembly(int which, int* result, int* effect);

extern "C" __attribute__((target("avx"))) Wide32 wide_peer(Wide32 value)
{
    return value + Wide32{1, 2, 3, 4, 5, 6, 7, 8};
}

extern "C" __attribute__((target("avx"))) Wrapped32 wrapped_peer(Wrapped32 value)
{
    return Wrapped32{wide_peer(value.lanes)};
}

extern "C" __attribute__((target("avx"))) Tagged32 tagged_peer(Tagged32 value)
{
    return Tagged32{wide_peer(value.lanes), value.tag + 7};
}

static __attribute__((target("avx"))) Wide32 pressure_peer(
    int first, double scale, Wide32 a, Wide32 b, Wide32 c, Wide32 d, Wide32 e,
    Wide32 f, Wide32 g, Wide32 h, Wide32 i, int last)
{
    assert(first == 7 && scale == 5.0 && last == 29);
    return a + b + c + d + e + f + g + h + i;
}

static __attribute__((target("avx"))) void observe_pressure()
{
    Wide32 args[9]{};
    for (int arg = 0; arg < 9; ++arg)
        for (int lane = 0; lane < 8; ++lane)
            args[arg][lane] = static_cast<float>(10 * arg + lane + 1);
    const auto actual = rustgm_exhaust_vector_registers(
        pressure_peer, 7, 5.0, args[0], args[1], args[2], args[3], args[4],
        args[5], args[6], args[7], args[8], 29);
    for (int lane = 0; lane < 8; ++lane)
        assert(actual[lane] == 360 + 9 * (lane + 1));
}

static __attribute__((target("avx"))) void observe_avx()
{
    const Wide32 input{1, 2, 3, 4, 5, 6, 7, 8};
    const auto actual = rustgm_wide(input);
    const auto wrapped = rustgm_wrapped(Wrapped32{input});
    const auto tagged = rustgm_tagged(Tagged32{input, 35});
    for (int lane = 0; lane < 8; ++lane)
    {
        assert(actual[lane] == 2 * (lane + 1));
        assert(wrapped.lanes[lane] == actual[lane]);
        assert(tagged.lanes[lane] == actual[lane]);
    }
    assert(tagged.tag == 42);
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


extern "C" int rustgm_variadic_wide(Wide32 fixed, Wide32 tail, double scale);

extern "C" __attribute__((target("avx"))) int variadic_wide_peer(Wide32 fixed, int tag, ...)
{
    std::va_list values;
    va_start(values, tag);
    const auto scale = va_arg(values, double);
    const auto tail = va_arg(values, Wide32);
    va_end(values);
    assert(tag == 43 && scale == 2.5);
    for (int lane = 0; lane < 8; ++lane)
    {
        assert(fixed[lane] == lane + 1);
        assert(tail[lane] == 18 - lane);
    }
    return 91;
}

static __attribute__((target("avx"))) void observe_variadic_wide()
{
    assert(rustgm_variadic_wide(Wide32{1,2,3,4,5,6,7,8}, Wide32{18,17,16,15,14,13,12,11}, 2.5) == 91);
}

extern "C" void rg_observe()
{
    if (__builtin_cpu_supports("avx"))
    {
        observe_avx();
        observe_pressure();
        observe_variadic_wide();
    }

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
