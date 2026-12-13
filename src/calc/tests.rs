use std::time::Instant;

use super::float512::F512;
use super::int512::{I512, U512};
use super::parser::is_maybe_calculable;
use super::{evaluate, evaluate_raw, evaluate_rich};

const U512_MAX_DEC: &str = "13407807929942597099574024998205846127479365820592393377723561443721764030073546976801874298166903427690031858186486050853753882811946569946433649006084095";
const TWO_POW_512_DEC: &str = "13407807929942597099574024998205846127479365820592393377723561443721764030073546976801874298166903427690031858186486050853753882811946569946433649006084096";
const TWO_POW_511_DEC: &str = "6703903964971298549787012499102923063739682910296196688861780721860882015036773488400937149083451713845015929093243025426876941405973284973216824503042048";

// Ground-truth 100 significant digits
const PI_100: &str = "3.141592653589793238462643383279502884197169399375105820974944592307816406286208998628034825342117068";
const E_100: &str = "2.718281828459045235360287471352662497757247093699959574966967627724076630353547594571382178525166427";
const SQRT2_100: &str = "1.414213562373095048801688724209698078569671875376948073176679737990732478462107038850387534327641573";

fn raw(expr: &str) -> String {
    evaluate_raw(expr).unwrap_or_else(|| panic!("expected Some for `{expr}`"))
}

// =========================================================================
// 1. Custom F512 (512-bit Floating-Point) Precision & Transcendental Tests
// =========================================================================

#[test]
fn test_f512_100_digit_constants_and_transcendentals() {
    assert_eq!(raw("N[Pi, 100]"), PI_100);
    assert_eq!(raw("N[E, 100]"), E_100);
    assert_eq!(raw("N[Sqrt[2], 100]"), SQRT2_100);

    // Repeating fraction to 50 digits
    assert_eq!(
        raw("N[1/7, 50]"),
        "0.14285714285714285714285714285714285714285714285714"
    );

    // Transcendental identities verified to 100 decimal digits!
    assert_eq!(raw("N[Exp[1], 100]"), E_100);
    assert_eq!(raw("N[Ln[Exp[50]], 100]"), "50");
    assert_eq!(raw("N[Exp[Ln[123456789]], 100]"), "123456789");
    assert_eq!(raw("N[Sin[1]^2 + Cos[1]^2, 100]"), "1");
    assert_eq!(raw("N[4 * ArcTan[1], 100]"), PI_100);
    assert_eq!(raw("N[Sin[ArcSin[7/10]], 100]"), "0.7");
    assert_eq!(raw("N[Cos[ArcCos[3/5]], 100]"), "0.6");
    assert_eq!(raw("N[Cosh[2]^2 - Sinh[2]^2, 100]"), "1");
    assert_eq!(raw("N[CubeRoot[2]^3, 100]"), "2");

    // 512-bit Gamma & real factorials: Gamma(1/2) = sqrt(pi), (1/2)! = sqrt(pi)/2
    assert_eq!(raw("N[Gamma[1/2], 80]"), raw("N[Sqrt[Pi], 80]"));
    assert_eq!(raw("N[(1/2)!, 80]"), raw("N[Sqrt[Pi]/2, 80]"));
    assert_eq!(raw("Gamma[6]"), "120");
    assert_eq!(raw("N[Gamma[-1/2], 60]"), raw("N[-2 * Sqrt[Pi], 60]"));

    // Exponent range far beyond IEEE 754 f64 (10^308): zero overflow!
    assert_eq!(raw("N[10^1000, 10]"), "1*10^1000");
    let big2 = raw("2^1000");
    assert!(big2.starts_with("1.071508607186267") && big2.ends_with("*10^301"));
    let f1000 = raw("1000!");
    assert!(f1000.starts_with("4.023872600770938") && f1000.ends_with("*10^2567"));
    let e1000 = raw("Exp[1000]");
    assert!(e1000.starts_with("1.970071114017047") && e1000.ends_with("*10^434"));

    // 512-bit precision survives cancellation where f64 fails completely
    assert_eq!(raw("Sqrt[2]^2"), "2");
    assert_eq!(raw("N[10^100 + 1 - 10^100, 50]"), "1");
    assert_eq!(raw("N[Sin[10^-50] / 10^-50, 50]"), "1");
}

#[test]
fn test_f512_low_level_arithmetic_invariants() {
    let a = F512::PI;
    let b = F512::E;
    let sum = a.add(b).unwrap();
    let back = sum.sub(b).unwrap();
    let diff = back.sub(a).unwrap();
    assert!(diff.zero || diff.exp < -505);

    let prod = a.mul(b).unwrap();
    let quot = prod.div(b).unwrap();
    let qdiff = quot.sub(a).unwrap();
    assert!(qdiff.zero || qdiff.exp < -505);

    let sq = F512::from_u64(3).sqrt().unwrap();
    let sq2 = sq.mul(sq).unwrap();
    let sdiff = sq2.sub(F512::from_u64(3)).unwrap();
    assert!(sdiff.zero || sdiff.exp < -505);
}

// =========================================================================
// 2. Code Block & Wolfram-Alpha Exact Fraction Formatting
// =========================================================================

#[test]
fn test_codeblock_wrapping_and_exact_fractions() {
    assert_eq!(evaluate("1 + 2 * 3"), Some("```\n7\n```".to_string()));
    assert_eq!(
        evaluate("1 / 3"),
        Some("```\n1/3\n≈ 0.3333333333333333\n```".to_string())
    );
    assert_eq!(
        evaluate("1 / 4"),
        Some("```\n1/4\n= 0.25\n```".to_string())
    );
    assert_eq!(
        evaluate("0.1 + 0.2"),
        Some("```\n3/10\n= 0.3\n```".to_string())
    );
    assert_eq!(evaluate("알수없는텍스트"), None);

    // Exact cancellation back to integer
    assert_eq!(raw("(1/3) * 3"), "1");
    assert_eq!(raw("1/7 + 2/7 + 4/7"), "1");
    assert_eq!(raw("100 / 4"), "25");
    assert_eq!(raw("0.1 + 0.2 + 0.7"), "1");
    assert_eq!(raw("Rationalize[0.1 + 0.2]"), "3/10");
    assert_eq!(raw("2^-3"), "1/8\n= 0.125");
    assert_eq!(raw("Sqrt[9/16]"), "3/4\n= 0.75");

    // 512-bit rational exactness: 2^500 + 0.5
    let big_half = raw("2^500 + 0.5");
    let lines: Vec<&str> = big_half.lines().collect();
    assert_eq!(lines.len(), 2);
    assert!(lines[0].ends_with("/2"));
    assert!(lines[1].starts_with("= ") && lines[1].ends_with("376.5"));
}

#[test]
fn test_trig_exact_special_angles_degrees_and_irrationals() {
    assert_eq!(raw("Sin[0]"), "0");
    assert_eq!(raw("Sin[Pi]"), "0");
    assert_eq!(raw("Sin[2*Pi]"), "0");
    assert_eq!(raw("Sin[Pi/2]"), "1");
    assert_eq!(raw("Sin[-Pi/2]"), "-1");
    assert_eq!(raw("Sin[Pi/6]"), "1/2\n= 0.5");
    assert_eq!(raw("Sin[30°]"), "1/2\n= 0.5");
    assert_eq!(raw("Sin[30 Degree]"), "1/2\n= 0.5");
    assert_eq!(raw("Cos[60°]"), "1/2\n= 0.5");
    assert_eq!(raw("Cos[Pi/2]"), "0");
    assert_eq!(raw("Cos[Pi]"), "-1");
    assert_eq!(raw("Tan[Pi/4]"), "1");
    assert_eq!(raw("Tan[45°]"), "1");
    assert!(raw("Tan[Pi/2]").contains("정의역"));

    // Irrationals must NEVER be misclassified as fractions
    for irr in [
        "Pi",
        "E",
        "Tau",
        "GoldenRatio",
        "EulerGamma",
        "Sqrt[2]",
        "Log[2]",
        "Sin[1]",
        "Cos[1]",
    ] {
        let out = raw(irr);
        assert!(
            !out.contains('/'),
            "irrational `{irr}` should not be shown as fraction, got `{out}`"
        );
    }
}

// =========================================================================
// 3. Wolfram Alpha Symbolic Differentiation, Integration, Limits, Solving
// =========================================================================

#[test]
fn test_wolfram_symbolic_d_and_replace_all() {
    assert_eq!(raw("D[x^3 + 2x^2 + 5, x]"), "3x^2 + 4x");
    assert_eq!(raw("D[x^3, {x, 2}]"), "6x");
    assert_eq!(raw("D[x^3, {x, 3}]"), "6");
    assert_eq!(raw("D[x(x + 1), x]"), "x + 1 + x");
    assert_eq!(raw("D[x^3 + 2x, x] /. x -> 3"), "29");
    assert_eq!(raw("D[Sin[x^2], x] /. x -> 0"), "0");
    assert_eq!(raw("D[Exp[2x], x] /. x -> 0"), "2");
    assert_eq!(raw("Deriv[x^3 + 2x, x, 3]"), "29");

    // Replacement rules `/.`
    assert_eq!(raw("x^2 + 2x + 1 /. x -> 5"), "36");
    assert_eq!(raw("x + 2y /. {x -> 3, y -> 4}"), "11");
    assert_eq!(raw("x(x + 1) /. x -> 6"), "42");
}

#[test]
fn test_wolfram_integrate_limit_solve_findroot() {
    // 512-bit Romberg Integration
    assert_eq!(raw("Integrate[Sin[x], {x, 0, Pi}]"), "2");
    assert_eq!(raw("Integrate[x^2, {x, 0, 1}]"), "1/3\n≈ 0.3333333333333333");
    assert_eq!(
        raw("N[Integrate[4 / (1 + x^2), {x, 0, 1}], 25]"),
        &PI_100[..26]
    );

    // 512-bit Limits
    assert_eq!(raw("Limit[Sin[x] / x, x -> 0]"), "1");
    assert_eq!(raw("Limit[(x^2 - 1) / (x - 1), x -> 1]"), "2");
    let lim_e = raw("N[Limit[(1 + 1/x)^x, x -> Infinity], 30]");
    assert_eq!(&lim_e[..25], &E_100[..25]);
    assert_eq!(raw("Limit[1 / x, x -> ∞]"), "0");
    assert!(raw("Limit[1 / x, x -> 0]").contains("일치하지"));

    // Exact & Complex Equation Solving (`Solve`)
    assert_eq!(raw("Solve[2x + 3 == 7, x]"), "x = 2");
    assert_eq!(raw("Solve[3x + 1 = 0, x]"), "x = -1/3");
    assert_eq!(raw("Solve[x^2 - 5x + 6 == 0, x]"), "x = 2, x = 3");
    assert_eq!(raw("Solve[x(x - 5) == 0, x]"), "x = 0, x = 5");
    assert_eq!(raw("Solve[x^2 - 4x + 4 == 0, x]"), "x = 2");
    assert_eq!(raw("Solve[x^2 + 1 == 0, x]"), "x = -i, x = i");
    assert_eq!(raw("Solve[x^2 - 2x + 5 == 0, x]"), "x = 1 - 2i, x = 1 + 2i");
    assert_eq!(
        raw("Solve[x^3 - 8 == 0, x]"),
        "x = 2, x = -1 - 1.732050807568877i, x = -1 + 1.732050807568877i"
    );

    // 512-bit Newton-Raphson `FindRoot`: 50 exact digits of the Dottie number (cos(x) = x)
    assert_eq!(
        raw("N[FindRoot[Cos[x] == x, {x, 0.5}], 50]"),
        "0.73908513321516064165531208767387340401341175890076"
    );
}

#[test]
fn test_wolfram_sum_product_table_functions_and_matrices() {
    assert_eq!(raw("Sum[i^2, {i, 1, 100}]"), "338350");
    assert_eq!(raw("Sum[1/i, {i, 1, 6}]"), "49/20\n= 2.45");
    assert_eq!(raw("Product[i, {i, 1, 50}] == 50!"), "True");
    assert_eq!(raw("Table[i^2, {i, 1, 5}]"), "{1, 4, 9, 16, 25}");
    assert_eq!(raw("Range[5]"), "{1, 2, 3, 4, 5}");
    assert_eq!(raw("Range[2, 10, 2]"), "{2, 4, 6, 8, 10}");

    // Wolfram function definitions with `x_` and recursion via `If`
    assert_eq!(raw("f[x_] := x^2 + 2x + 1; f[10]"), "121");
    assert_eq!(
        raw("fact[n_] := If[n <= 1, 1, n * fact[n - 1]]; fact[50]"),
        "30414093201713378043612608166064768844377641568960512000000000000"
    );
    assert_eq!(raw("a = {10, 20, 30}; a[[2]] + a[0]"), "30");

    // Statistics & Linear Algebra (exact rational!)
    assert_eq!(raw("Mean[{1, 2, 4}]"), "7/3\n≈ 2.3333333333333333");
    assert_eq!(raw("Median[{10, 2, 8, 4}]"), "6");
    assert_eq!(raw("Variance[{2, 4, 4, 4, 5, 5, 7, 9}]"), "4");
    assert_eq!(raw("StandardDeviation[{2, 4, 4, 4, 5, 5, 7, 9}]"), "2");
    assert_eq!(raw("Dot[{1, 2, 3}, {4, 5, 6}]"), "32");
    assert_eq!(raw("Cross[{1, 0, 0}, {0, 1, 0}]"), "{0, 0, 1}");
    assert_eq!(raw("Norm[{3, 4}]"), "5");
    assert_eq!(raw("Det[{{1, 2}, {3, 4}}]"), "-2");
    assert_eq!(raw("Det[{{6, 1, 1}, {4, -2, 5}, {2, 8, 7}}]"), "-306");
    assert_eq!(raw("Det[{{1/2, 1/3}, {1/4, 1/5}}]"), "1/60\n≈ 0.0166666666666667");
    assert_eq!(raw("Tr[{{1, 2}, {3, 4}}]"), "5");
    assert_eq!(raw("Transpose[{{1, 2, 3}, {4, 5, 6}}]"), "{{1, 4}, {2, 5}, {3, 6}}");
    assert_eq!(raw("Inverse[{{1, 2}, {3, 4}}]"), "{{-2, 1}, {3/2, -1/2}}");
}

// =========================================================================
// 4. 512-bit Exact Integer, Bitwise & Number Theory Tests
// =========================================================================

#[test]
fn test_512bit_exact_boundaries_and_bitwise() {
    assert_eq!(raw("2^512 - 1"), U512_MAX_DEC);
    assert_eq!(raw("2^512"), TWO_POW_512_DEC);
    assert_eq!(raw("2^511"), TWO_POW_511_DEC);
    assert_eq!(raw("(1 << 512) - 1"), U512_MAX_DEC);
    assert_eq!(raw("U512Max"), U512_MAX_DEC);
    assert_eq!(raw("I512Max + 1"), TWO_POW_511_DEC);
    assert_eq!(raw("I512Min"), format!("-{TWO_POW_511_DEC}"));
    assert_eq!(raw("-(2^512 - 1)"), format!("-{U512_MAX_DEC}"));

    let hex_512 = format!("0x{}", "f".repeat(128));
    assert_eq!(raw(&hex_512), U512_MAX_DEC);
    assert_eq!(raw("Hex[2^512 - 1]"), format!("0x{}", "f".repeat(128)));
    assert_eq!(raw("Bin[2^64 - 1]"), format!("0b{}", "1".repeat(64)));
    assert_eq!(raw("Oct[511]"), "0o777");
    assert_eq!(raw("BaseForm[255, 36]"), "73");

    for bits in [64, 128, 192, 256, 320, 384, 448, 511] {
        assert_eq!(raw(&format!("((2^{bits} - 1) + 1) == 2^{bits}")), "True");
        assert_eq!(raw(&format!("(2^{bits} - 1) == (1 << {bits}) - 1")), "True");
    }

    // Bitwise ops up to 512 bits
    assert_eq!(raw("0xff & 0x0f"), "15");
    assert_eq!(raw("0xf0 | 0x0f"), "255");
    assert_eq!(raw("0xff ^^ 0x0f"), "240");
    assert_eq!(raw("0xff xor 0x0f"), "240");
    assert_eq!(raw("~0"), "-1");
    assert_eq!(raw("(-1) & 0xff"), "255");
    assert_eq!(raw("(-16) >> 2"), "-4");
    assert_eq!(raw("rol(1, 511, 512) == 2^511"), "True");
    assert_eq!(raw("ror(1, 1, 512) == 2^511"), "True");
    assert_eq!(raw("BitLength[2^512 - 1]"), "512");
    assert_eq!(raw("PopCount[2^512 - 1]"), "512");
    assert_eq!(raw("CTZ[2^500]"), "500");
    assert!(raw("1 << 513").contains("512비트"));
}

#[test]
fn test_512bit_number_theory_and_combinatorics() {
    assert_eq!(raw("IntegerSqrt[2^500] == 2^250"), "True");
    assert_eq!(raw("IntegerSqrt[2^512 - 1] == 2^256 - 1"), "True");
    assert_eq!(raw("Sqrt[2^400] == 2^200"), "True");
    assert_eq!(raw("CubeRoot[2^300] == 2^100"), "True");
    assert_eq!(raw("Surd[3^50, 5] == 3^10"), "True");
    assert_eq!(raw("Log2[2^500]"), "500");
    assert_eq!(raw("Log10[10^100]"), "100");
    assert_eq!(raw("Log[3, 3^100]"), "100");

    assert_eq!(raw("GCD[2^400 - 1, 2^300 - 1] == 2^100 - 1"), "True");
    assert_eq!(raw("LCM[12, 18, 20]"), "180");
    assert_eq!(raw("Mod[-1, 5]"), "4");
    assert_eq!(raw("Quotient[-7, 2]"), "-4");

    assert_eq!(raw("PowerMod[2, 500, 1000000007]"), "390483007");
    assert_eq!(raw("p = 2^255 - 19; PowerMod[5, p - 1, p]"), "1");
    assert_eq!(
        raw("p = 2^255 - 19; a = 123456789012345678901234567890; Mod[a * ModularInverse[a, p], p]"),
        "1"
    );

    // Primality, factoring, divisors, EulerPhi
    assert_eq!(raw("PrimeQ[2]"), "True");
    assert_eq!(raw("PrimeQ[561]"), "False"); // Carmichael
    assert_eq!(raw("PrimeQ[1729]"), "False"); // Carmichael
    assert_eq!(raw("PrimeQ[2^127 - 1]"), "True");
    assert_eq!(raw("PrimeQ[2^255 - 19]"), "True");
    assert_eq!(raw("PrimeQ[(2^61 - 1) * (2^89 - 1)]"), "False");
    assert_eq!(raw("NextPrime[100]"), "101");
    assert_eq!(raw("NextPrime[101]"), "103");
    assert_eq!(raw("Prime[100]"), "541");
    assert_eq!(raw("PrimePi[100]"), "25");
    assert_eq!(raw("FactorInteger[360]"), "2^3 * 3^2 * 5");
    assert_eq!(raw("FactorInteger[1000000007]"), "1000000007");
    assert_eq!(raw("Divisors[12]"), "{1, 2, 3, 4, 6, 12}");
    assert_eq!(raw("EulerPhi[36]"), "12");
    assert_eq!(raw("EvenQ[42] && OddQ[43] && CoprimeQ[14, 15]"), "True");

    // Combinatorics & sequences up to 512-bit
    assert_eq!(raw("98!").len(), 154);
    assert_eq!(raw("Binomial[100, 50]"), "100891344545564193334812497256");
    assert_eq!(raw("CatalanNumber[10]"), "16796");
    assert_eq!(raw("Fibonacci[100]"), "354224848179261915075");
    assert_eq!(raw("Fibonacci[738]").len(), 154);
    assert_eq!(raw("Fibonacci[738] == Fibonacci[737] + Fibonacci[736]"), "True");
}

#[test]
fn test_512bit_randomized_arithmetic_laws() {
    let mut seed: u64 = 0xDEAD_BEEF_CAFE_BABEu64;
    let mut next_u64 = || -> u64 {
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        seed.wrapping_mul(0x2545_F491_4F6C_DD1Du64)
    };
    let mut rand_u512 = |limbs: usize| -> U512 {
        let mut arr = [0u64; 9];
        for slot in arr.iter_mut().take(limbs.min(8)) {
            *slot = next_u64();
        }
        U512(arr)
    };

    for limbs_a in 1..=8 {
        for limbs_b in 1..=limbs_a {
            let a = rand_u512(limbs_a);
            let mut b = rand_u512(limbs_b);
            if b.is_zero() {
                b = U512::ONE;
            }
            let (q, r) = a.div_rem(b).unwrap();
            assert!(r < b);
            assert_eq!(q.checked_mul(b).unwrap().checked_add(r).unwrap(), a);
        }
    }

    for _ in 0..50 {
        let a = rand_u512(4);
        let b = rand_u512(4);
        let p = a.checked_mul(b).unwrap();
        assert_eq!(p, b.checked_mul(a).unwrap());
        assert_eq!(U512::parse_radix(&p.to_string(), 10), Some(p));
        assert_eq!(U512::parse_radix(&p.to_radix_string(16).unwrap(), 16), Some(p));
    }

    for shift in (1u32..=512).step_by(17) {
        let n = U512::ONE
            .checked_shl(shift)
            .unwrap()
            .checked_sub(U512::ONE)
            .unwrap();
        let r = n.isqrt();
        assert!(r.checked_mul(r).unwrap() <= n);
        let r1 = r.checked_add(U512::ONE).unwrap();
        if let Some(r1_sq) = r1.checked_mul(r1) {
            assert!(r1_sq > n);
        }
    }
}

// =========================================================================
// 5. Precedence, Unicode, Uppercase Compat, Fast-Reject, and DoS Safety
// =========================================================================

#[test]
fn test_precedence_unicode_and_uppercase_compat() {
    assert_eq!(raw("-2^2"), "-4");
    assert_eq!(raw("(-2)^2"), "4");
    assert_eq!(raw("2^3^2"), "512");
    assert_eq!(raw("-5!"), "-120");
    assert_eq!(raw("2(3 + 4)"), "14");
    assert_eq!(raw("(1 + 2)(3 + 4)"), "21");
    assert_eq!(raw("2 Sin[Pi/6]"), "1");
    assert_eq!(raw("3 × 4 ÷ 2 − 1"), "5");
    assert_eq!(raw("√16 + √25"), "9");
    assert_eq!(raw("3² + 4²"), "25");
    assert_eq!(raw("2³"), "8");
    assert_eq!(raw("5 ≤ 5 && 6 ≥ 5 && 3 ≠ 4"), "True");

    // Full UPPERCASE compatibility (as produced by extract_call_query)
    assert_eq!(raw("SIN[PI / 6]"), "1/2\n= 0.5");
    assert_eq!(raw("SUM[I^2, {I, 1, 100}]"), "338350");
    assert_eq!(raw("SOLVE[X^2 - 5X + 6 == 0, X]"), "x = 2, x = 3");
    assert_eq!(raw("D[X^3 + 2X, X] /. X -> 3"), "29");
    assert_eq!(raw("0XFF + 0B1010 + 0O10"), "273");
}

#[test]
fn test_fast_reject_and_no_false_positives() {
    let non_math_cases = [
        "",
        "   ",
        "안녕",
        "서울 날씨",
        "니얼굴",
        "ㅗ",
        "블루프린트",
        "알수없는메시지XYZ",
        "1더하기1",
        "hello",
        "hello world",
        "i",
        "I",
        "URFACE",
        "BLUEPRINT",
        "MIDDLEFINGER",
        "PING",
        "foo(1, 2)",
        "foo[1, 2]",
        "a + b",
        "a = b",
        "<@123456789012345678>",
        "<#123456789012345678>",
        "<:pepe:123456789012345678>",
        "https://x.com/user/status/123",
        ":)",
        ":-)",
        "???",
        "...",
        "!!!",
        "1 2 3",
        "2026 05 01",
        "10 +",
        "(1 + 2",
        "1 + 2)",
        "0x12g",
        "0b102",
        "1 + 2 = 3",
        "/* unclosed",
        "(* unclosed",
        "()",
        "1e+",
        "$100",
        "#tag",
        "@user",
    ];
    for case in non_math_cases {
        assert_eq!(
            evaluate(case),
            None,
            "non-math input `{case}` must return None"
        );
    }

    assert!(!is_maybe_calculable("서울 날씨"));
    assert!(!is_maybe_calculable("알수없는메시지XYZ"));
    assert!(!is_maybe_calculable("BLUEPRINT"));
    assert!(!is_maybe_calculable("hello world"));
    assert!(!is_maybe_calculable("i"));
    assert!(!is_maybe_calculable("<@123456789>"));
    assert!(!is_maybe_calculable(":)"));
    assert!(is_maybe_calculable("Pi"));
    assert!(is_maybe_calculable("N[Pi, 100]"));
    assert!(is_maybe_calculable("Sin[30°]"));
}

#[test]
fn test_fast_reject_speed_budget() {
    let samples = [
        "서울 날씨 알려줘",
        "알수없는메시지XYZ",
        "BLUEPRINT",
        "hello world how are you",
        "<@123456789012345678>",
        "https://x.com/user/status/123",
        "ㅋㅋㅋ 진짜 웃기네",
        "(unbalanced parens",
        "plain_unknown_word",
        ":)",
    ];
    let start = Instant::now();
    for _ in 0..10_000 {
        for s in samples {
            assert!(evaluate(s).is_none());
        }
    }
    let elapsed = start.elapsed();
    assert!(
        elapsed.as_millis() < 500,
        "100k non-math rejections took {:?}, expected < 500ms",
        elapsed
    );
}

#[test]
fn test_dos_and_error_guards() {
    // Infinite recursion hits call-depth guard cleanly
    assert!(raw("f[x_] := f[x + 1]; f[0]").contains("재귀"));

    // Deeply nested parens rejected by parser depth limit without stack overflow
    let deep = format!("{}1{}", "(".repeat(200), ")".repeat(200));
    assert_eq!(evaluate(&deep), None);

    // Oversized input rejected immediately
    let huge_input = "1+".repeat(1500) + "1";
    assert_eq!(evaluate(&huge_input), None);

    // List bomb hits element budget cleanly
    assert!(raw("Range[100000]").contains("리스트"));

    // Step bomb in Sum hits step budget cleanly
    assert!(raw("Sum[i, {i, 1, 1000000}]").contains("한도"));

    // Division by zero & domain errors (plain text, never wrapped in code blocks)
    let div0 = evaluate("1 / 0").expect("div0 error");
    assert!(div0.contains("0으로") && !div0.contains("```"));
    let div0_rich = evaluate_rich("1 / 0").expect("div0 rich error");
    assert!(div0_rich.text.contains("0으로") && !div0_rich.text.contains("```"));
    assert!(div0_rich.image.is_none());
    assert!(raw("1 / 0").contains("0으로"));
    assert!(raw("Mod[5, 0]").contains("0으로"));
    assert!(raw("0^-1").contains("0으로"));
    assert!(raw("(-1)!").contains("정의역"));
    assert!(raw("Sqrt[-1]").contains("정의역"));
    assert!(raw("Log[-1]").contains("정의역"));
    assert!(raw("ModularInverse[2, 4]").contains("정의역"));
    assert!(raw("FactorInteger[1]").contains("정의역"));
    assert!(raw("Inverse[{{1, 2}, {2, 4}}]").contains("특이"));

    // Internal invariants
    assert_eq!(I512::from_parts(true, U512::ZERO), I512::ZERO);
    assert_eq!(U512::BIT512_MAX.to_string(), U512_MAX_DEC);
}

// =========================================================================
// 6. 2D, 3D, Polar, Parametric, Auto-Plot & Wolfram Analyze Tests
// =========================================================================

fn assert_valid_png(bytes: &[u8], expected_w: u32, expected_h: u32) {
    assert!(bytes.len() > 2048, "PNG too small: {} bytes", bytes.len());
    assert_eq!(&bytes[..8], b"\x89PNG\r\n\x1a\n", "missing PNG header");
    let img = image::load_from_memory(bytes).expect("valid PNG decode").to_rgba8();
    assert_eq!((img.width(), img.height()), (expected_w, expected_h));
    // Rounded corners sit on a transparent background
    for &(x, y) in &[
        (0, 0),
        (expected_w - 1, 0),
        (0, expected_h - 1),
        (expected_w - 1, expected_h - 1),
    ] {
        assert_eq!(img.get_pixel(x, y)[3], 0, "corner ({x},{y}) should be transparent");
    }
    assert_eq!(
        img.get_pixel(expected_w / 2, expected_h / 2)[3],
        255,
        "center pixel should be opaque"
    );
}

#[test]
fn test_plot_2d_multi_curve_and_asymptotes() {
    let single = evaluate_rich("Plot[Sin[x], {x, -2Pi, 2Pi}]").expect("Plot[Sin[x]]");
    assert!(single.text.contains("Domain:"));
    assert!(single.text.contains("Zeros:"));
    assert_valid_png(single.image.as_deref().expect("PNG attached"), 1080, 680);

    // Multi-curve with legend + uppercase compat
    let multi = evaluate_rich("PLOT[{SIN[X], COS[X]}, {X, -2PI, 2PI}]").expect("multi plot");
    assert_valid_png(multi.image.as_deref().expect("PNG attached"), 1080, 680);

    // Asymptotes (tan(x), 1/x) must render cleanly without panicking
    let asym = evaluate_rich("Plot[Tan[x], {x, -Pi, Pi}]").expect("Plot[Tan[x]]");
    assert_valid_png(asym.image.as_deref().expect("PNG attached"), 1080, 680);
}

#[test]
fn test_plot_3d_polar_and_parametric() {
    let p3d = evaluate_rich("Plot3D[Sin[x^2 + y^2], {x, -3, 3}, {y, -3, 3}]").expect("Plot3D");
    assert!(p3d.text.contains("Peak:"));
    assert_valid_png(p3d.image.as_deref().expect("PNG attached"), 1100, 760);

    let polar = evaluate_rich("PolarPlot[1 + Cos[3t], {t, 0, 2Pi}]").expect("PolarPlot");
    assert_valid_png(polar.image.as_deref().expect("PNG attached"), 920, 760);

    let param =
        evaluate_rich("ParametricPlot[{Sin[3t], Sin[4t]}, {t, 0, 2Pi}]").expect("ParametricPlot");
    assert_valid_png(param.image.as_deref().expect("PNG attached"), 960, 760);
}

#[test]
fn test_auto_plots_and_wolfram_analyze() {
    // Definite integral attaches shaded area PNG
    let integ = evaluate_rich("Integrate[Sin[x], {x, 0, Pi}]").expect("Integrate");
    assert_eq!(integ.text, "```\n2\n```");
    assert_valid_png(integ.image.as_deref().expect("integral PNG"), 1080, 680);

    // Solve attaches root-marked PNG
    let solve = evaluate_rich("Solve[x^2 - 5x + 6 == 0, x]").expect("Solve");
    assert_eq!(solve.text, "```\nx = 2, x = 3\n```");
    assert_valid_png(solve.image.as_deref().expect("solve PNG"), 1080, 680);

    // Symbolic D attaches f vs f' comparison PNG
    let deriv = evaluate_rich("D[x^3 - 3x, x]").expect("D");
    assert_eq!(deriv.text, "```\n3x^2 - 3\n```");
    assert_valid_png(deriv.image.as_deref().expect("deriv PNG"), 1080, 680);

    // Analyze on integer vs function
    let num_card = evaluate_rich("Analyze[360]").expect("Analyze[360]");
    assert!(num_card.text.contains("2^3 * 3^2 * 5"));
    assert!(num_card.text.contains("EulerPhi:  96"));
    assert!(num_card.image.is_none());

    let fn_card = evaluate_rich("Analyze[x^3 - 3x]").expect("Analyze[x^3 - 3x]");
    assert!(fn_card.text.contains("f'(x):"));
    assert!(fn_card.text.contains("Roots:"));
    assert_valid_png(fn_card.image.as_deref().expect("analyze PNG"), 1080, 680);
}

// =========================================================================
// 7. Fourier Series, Taylor Series, Laplace Transform, Symbolic Algebra,
//    Linear Algebra, Special Functions, Waveforms, Stats & Optimization
// =========================================================================

#[test]
fn test_fourier_taylor_and_laplace_transforms() {
    // Exact Wolfram FourierTrigSeries on discontinuous square wave Sign[Sin[x]]
    let ft = evaluate_rich("FourierTrigSeries[Sign[Sin[x]], x, 7]").expect("FourierTrigSeries");
    assert_eq!(
        ft.text,
        "```\n(4 sin(x))/pi + (4 sin(3x))/(3pi) + (4 sin(5x))/(5pi) + (4 sin(7x))/(7pi)\n```"
    );
    assert_valid_png(ft.image.as_deref().expect("fourier PNG"), 1080, 680);

    // FourierCosSeries & FourierSinSeries
    assert_eq!(
        raw("FourierCosSeries[x, x, 3]"),
        "pi/2 - (4 cos(x))/pi - (4 cos(3x))/(9pi)"
    );
    assert_eq!(
        raw("FourierSinSeries[1, x, 3]"),
        "(4 sin(x))/pi + (4 sin(3x))/(3pi)"
    );

    // Taylor Series + Normal + comparison plot
    let ts = evaluate_rich("Series[Sin[x], {x, 0, 7}]").expect("Series[Sin[x]]");
    assert_eq!(
        ts.text,
        "```\nx - x^3/6 + x^5/120 - x^7/5040 + O(x^8)\n```"
    );
    assert_valid_png(ts.image.as_deref().expect("series PNG"), 1080, 680);
    assert_eq!(
        raw("Normal[Series[Exp[x], {x, 0, 4}]]"),
        "1 + x + x^2/2 + x^3/6 + x^4/24"
    );
    assert_eq!(
        raw("Series[Ln[1 + x], {x, 0, 4}]"),
        "x - x^2/2 + x^3/3 - x^4/4 + O(x^5)"
    );

    // LaplaceTransform including fused shorthand `sinh7t` and space shorthand `sinh 7t`
    let lt = evaluate_rich("LaplaceTransform[sinh7t, t, s]").expect("LaplaceTransform[sinh7t]");
    assert_eq!(lt.text, "```\n7 / (s^2 - 49)\n```");
    assert_valid_png(lt.image.as_deref().expect("laplace PNG"), 1080, 680);
    assert_eq!(raw("LaplaceTransform[sinh 7t, t, s]"), "7 / (s^2 - 49)");
    assert_eq!(raw("LaplaceTransform[Sinh[7t], t, s]"), "7 / (s^2 - 49)");
    assert_eq!(raw("LaplaceTransform[t^3, t, s]"), "6 / s^4");
    assert_eq!(raw("LaplaceTransform[Cos[3t], t, s]"), "s / (s^2 + 9)");
    assert_eq!(
        raw("LaplaceTransform[e^(2t) * Sin[3t], t, s]"),
        "3 / ((s - 2)^2 + 9)"
    );
    assert_eq!(
        raw("LaplaceTransform[DiracDelta[t - 3], t, s]"),
        "e^(-3s)"
    );

    // InverseLaplaceTransform
    let ilt = evaluate_rich("InverseLaplaceTransform[7 / (s^2 - 49), s, t]")
        .expect("InverseLaplaceTransform");
    assert_eq!(ilt.text, "```\nsinh(7t)\n```");
    assert_valid_png(ilt.image.as_deref().expect("inv laplace PNG"), 1080, 680);
    assert_eq!(
        raw("InverseLaplaceTransform[3 / (s^2 + 9), s, t]"),
        "sin(3t)"
    );
    assert_eq!(
        raw("InverseLaplaceTransform[6 / s^4, s, t]"),
        "t^3"
    );
    assert_eq!(
        raw("InverseLaplaceTransform[1 / (s^2 + 2s + 5), s, t]"),
        "e^(-t) * 1/2 * sin(2t)"
    );
}

#[test]
fn test_symbolic_algebra_indefinite_integrate_and_cubic_solve() {
    assert_eq!(raw("Expand[(x + 2)^3 * (x - 1)]"), "x^4 + 5x^3 + 6x^2 - 4x - 8");
    assert_eq!(raw("Expand[(a + b)^3]"), "3 * a * b^2 + 3 * a^2 * b + a^3 + b^3");
    assert_eq!(raw("Factor[x^3 - 1]"), "(x - 1) * (x^2 + x + 1)");
    assert_eq!(raw("Factor[2x^2 + 4x - 6]"), "2 * (x + 3) * (x - 1)");
    assert_eq!(raw("Factor[x^4 - 16]"), "(x + 2) * (x - 2) * (x^2 + 4)");
    assert_eq!(raw("Factor[360]"), "2^3 * 3^2 * 5");

    assert_eq!(raw("Simplify[Cos[x]^2 + Sin[x]^2]"), "1");
    assert_eq!(raw("Simplify[Cosh[x]^2 - Sinh[x]^2]"), "1");
    assert_eq!(raw("Simplify[Ln[Exp[x]]]"), "x");
    assert_eq!(raw("Simplify[(x^2 - 1) / (x - 1)]"), "x + 1");

    // Indefinite symbolic integration
    assert_eq!(raw("Integrate[3x^2 + 2x + 1, x]"), "x^3 + x^2 + x");
    assert_eq!(raw("Integrate[Cos[2x], x]"), "sin(2x) / 2");
    assert_eq!(raw("Integrate[1 / x, x]"), "ln(x)");

    // Improper NIntegrate with Infinity: ∫_0^∞ e^(-x^2) dx = sqrt(pi)/2 ≈ 0.88622692545
    let gauss = raw("NIntegrate[Exp[-x^2], {x, 0, Infinity}]");
    assert!(gauss.starts_with("0.88622692"), "got {gauss}");

    // Higher-degree exact rational-root Solve
    assert_eq!(raw("Solve[x^3 - 6x^2 + 11x - 6 == 0, x]"), "x = 1, x = 2, x = 3");
}

#[test]
fn test_linear_algebra_special_waveforms_stats_and_optimize() {
    // Linear algebra
    assert_eq!(
        raw("LinearSolve[{{2, 1}, {1, 3}}, {5, 5}]"),
        "{2, 1}"
    );
    assert_eq!(
        raw("RowReduce[{{1, 2, 3}, {2, 4, 6}}]"),
        "{{1, 2, 3}, {0, 0, 0}}"
    );
    assert_eq!(raw("MatrixRank[{{1, 2, 3}, {2, 4, 6}, {1, 0, 1}}]"), "2");
    assert_eq!(raw("IdentityMatrix[2]"), "{{1, 0}, {0, 1}}");
    assert_eq!(
        raw("MatrixPower[{{1, 1}, {1, 0}}, 6]"),
        "{{13, 8}, {8, 5}}"
    );
    assert_eq!(raw("Eigenvalues[{{2, 0}, {0, 5}}]"), "{5, 2}");
    assert_eq!(raw("Eigenvalues[{{0, -1}, {1, 0}}]"), "{i, -i}");
    assert_eq!(raw("Eigenvalues[{{3, 0, 0}, {0, 1, 0}, {0, 0, -2}}]"), "{3, 1, -2}");

    // Special functions & number theory
    assert!(raw("Erf[1]").starts_with("0.84270079"));
    assert!(raw("Erfc[1]").starts_with("0.15729920"));
    assert!(raw("Zeta[2]").starts_with("1.64493406"));
    assert_eq!(raw("Zeta[-1]"), "-1/12\n≈ -0.0833333333333333");
    assert_eq!(raw("Zeta[0]"), "-1/2\n= -0.5");
    assert_eq!(raw("Sinc[0]"), "1");
    assert_eq!(raw("HarmonicNumber[4]"), "25/12\n≈ 2.0833333333333333");
    assert_eq!(raw("BernoulliB[6]"), "1/42\n≈ 0.0238095238095238");
    assert_eq!(raw("DivisorSigma[1, 12]"), "28");
    assert_eq!(raw("MoebiusMu[30]"), "-1");
    assert_eq!(raw("MoebiusMu[12]"), "0");
    assert_eq!(raw("ContinuedFraction[Pi, 5]"), "{3, 7, 15, 1, 292}");
    assert_eq!(raw("FromContinuedFraction[{3, 7, 15, 1}]"), "355/113\n≈ 3.1415929203539823");

    // Waveforms & stats
    assert_eq!(raw("UnitStep[-1]"), "0");
    assert_eq!(raw("UnitStep[0]"), "1");
    assert_eq!(raw("SquareWave[0.25]"), "1");
    assert_eq!(raw("SquareWave[0.75]"), "-1");
    assert_eq!(raw("HarmonicMean[{2, 3, 6}]"), "3");
    assert_eq!(raw("RootMeanSquare[{3, 4}]"), "3.535533905932738");
    assert_eq!(raw("Correlation[{1, 2, 3}, {2, 4, 6}]"), "1");
    assert_eq!(raw("Accumulate[{1, 2, 3, 4}]"), "{1, 3, 6, 10}");
    assert_eq!(raw("Differences[{1, 4, 9, 16}]"), "{3, 5, 7}");
    assert_eq!(raw("Flatten[{{1, {2}}, 3}]"), "{1, 2, 3}");

    // Optimization with plot
    let opt = evaluate_rich("NMaximize[-x^2 + 4x + 1, {x, -2, 6}]").expect("NMaximize");
    assert_eq!(opt.text, "```\n{5, {x -> 2}}\n```");
    assert_valid_png(opt.image.as_deref().expect("optimize PNG"), 1080, 680);

    // Ensure fused shorthand doesn't break non-math rejection ("cost", "since", "sin city")
    assert_eq!(evaluate("cost of coffee"), None);
    assert_eq!(evaluate("since yesterday"), None);
    assert_eq!(evaluate("sin city"), None);
}

#[test]
#[ignore]
fn generate_sample_plot_previews() {
    let dir = std::env::var("PLOT_PREVIEW_DIR").expect("set PLOT_PREVIEW_DIR");
    std::fs::create_dir_all(&dir).unwrap();
    let samples = [
        ("plot2d_multi.png", "Plot[{Sin[x], Cos[x], Sin[x]*Cos[x]}, {x, -2Pi, 2Pi}]"),
        ("plot_integral.png", "Integrate[Sin[x] + 0.4*Cos[2x], {x, 0, Pi}]"),
        ("plot_solve.png", "Solve[x^2 - 5x + 6 == 0, x]"),
        ("plot_analyze.png", "Analyze[x^3 - 3x]"),
        ("plot_polar.png", "PolarPlot[1 + 0.6*Cos[5t], {t, 0, 2Pi}]"),
        ("plot_parametric.png", "ParametricPlot[{16*Sin[t]^3, 13*Cos[t] - 5*Cos[2t] - 2*Cos[3t] - Cos[4t]}, {t, 0, 2Pi}]"),
        ("plot3d_ripple.png", "Plot3D[Sin[Sqrt[x^2 + y^2]] / (0.4 + 0.15*(x^2 + y^2)), {x, -6, 6}, {y, -6, 6}]"),
        ("plot3d_saddle.png", "Plot3D[Sin[x] * Cos[y], {x, -Pi, Pi}, {y, -Pi, Pi}]"),
        ("plot_fourier.png", "FourierTrigSeries[Sign[Sin[x]], x, 7]"),
        ("plot_series.png", "Series[Sin[x], {x, 0, 7}]"),
        ("plot_laplace.png", "LaplaceTransform[sinh7t, t, s]"),
    ];
    for (filename, expr) in samples {
        let out = evaluate_rich(expr).unwrap_or_else(|| panic!("failed: {expr}"));
        let bytes = out.image.unwrap_or_else(|| panic!("no image: {expr}"));
        let path = format!("{dir}/{filename}");
        std::fs::write(&path, &bytes).unwrap();
        println!("Wrote {path} ({} KB) -> {}", bytes.len() / 1024, out.text.replace('\n', " | "));
    }
}
