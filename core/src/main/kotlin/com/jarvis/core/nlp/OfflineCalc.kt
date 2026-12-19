package com.jarvis.core.nlp

import java.math.BigDecimal
import java.math.RoundingMode

/**
 * Счёт без интернета: «посчитай двести тридцать умножить на семь», «сколько будет 15 процентов от 2400»,
 * «12,5 разделить на 4». Понимает числа словами и цифрами, + − × ÷, проценты и «в квадрате».
 * Возвращает null, если во фразе нет понятного выражения — тогда фраза идёт дальше (облако, модель).
 */
object OfflineCalc {

    private val LEAD = listOf(
        "посчитай", "подсчитай", "вычисли", "сосчитай", "реши", "скажи", "сколько будет", "сколько это", "сколько",
        "а сколько", "будет", "пожалуйста", "джарвис",
    )

    private val UNITS = mapOf(
        "ноль" to 0, "один" to 1, "одна" to 1, "одну" to 1, "два" to 2, "две" to 2, "три" to 3, "четыре" to 4,
        "пять" to 5, "шесть" to 6, "семь" to 7, "восемь" to 8, "девять" to 9, "десять" to 10,
        "одиннадцать" to 11, "двенадцать" to 12, "тринадцать" to 13, "четырнадцать" to 14, "пятнадцать" to 15,
        "шестнадцать" to 16, "семнадцать" to 17, "восемнадцать" to 18, "девятнадцать" to 19,
        // Родительный падеж: «процентов от двух тысяч», «от пяти»
        "одного" to 1, "одной" to 1, "двух" to 2, "трех" to 3, "четырех" to 4, "пяти" to 5, "шести" to 6,
        "семи" to 7, "восьми" to 8, "девяти" to 9, "десяти" to 10,
    )
    private val TENS = mapOf(
        "двадцать" to 20, "тридцать" to 30, "сорок" to 40, "пятьдесят" to 50, "шестьдесят" to 60,
        "семьдесят" to 70, "восемьдесят" to 80, "девяносто" to 90,
    )
    private val HUNDREDS = mapOf(
        "сто" to 100, "двести" to 200, "триста" to 300, "четыреста" to 400, "пятьсот" to 500,
        "шестьсот" to 600, "семьсот" to 700, "восемьсот" to 800, "девятьсот" to 900,
    )
    private val THOUSAND = setOf("тысяча", "тысячи", "тысяч", "тысячу", "тысячах")
    private val MILLION = setOf("миллион", "миллиона", "миллионов")

    private sealed class Tok {
        data class Num(val v: BigDecimal) : Tok()
        data class Op(val op: Char) : Tok()
        object Square : Tok()
        object PercentOf : Tok()
    }

    fun answer(text: String): String? {
        val result = evaluate(text) ?: return null
        return "Получается ${format(result)}, сэр."
    }

    /** Значение выражения или null, если это не вычисление. */
    fun evaluate(text: String): BigDecimal? {
        var t = " " + text.lowercase()
            .replace('ё', 'е')
            .replace("×", " * ").replace("÷", " / ").replace("−", " - ")
            .replace(Regex("[?!«»\"]"), " ") + " "
        // 12,5 → 12.5 (только между цифрами), остальные запятые — пробел.
        t = t.replace(Regex("(\\d),(\\d)"), "$1.$2").replace(",", " ")
        t = t.replace(Regex("(\\d)\\s*%"), "$1 процентов ")
        t = t.replace(Regex("([\\d.]+)\\s*([-+*/x])\\s*(?=[\\d.])"), "$1 $2 ")
        var words = t.split(Regex("\\s+")).filter { it.isNotBlank() }
        // Вводные слова в начале не мешают.
        var changed = true
        while (changed && words.isNotEmpty()) {
            changed = false
            for (lead in LEAD) {
                val parts = lead.split(' ')
                if (words.size >= parts.size && words.subList(0, parts.size) == parts) {
                    words = words.drop(parts.size); changed = true; break
                }
            }
        }
        words = words.filter { it !in setOf("равно", "будет", "пожалуйста", "сэр") }
        val toks = tokenize(words) ?: return null
        if (toks.none { it is Tok.Op || it is Tok.Square || it is Tok.PercentOf }) return null
        return runCatching { compute(toks) }.getOrNull()
    }

    private fun tokenize(words: List<String>): List<Tok>? {
        val out = ArrayList<Tok>()
        var i = 0
        while (i < words.size) {
            val w = words[i]
            val next = words.getOrNull(i + 1)
            when {
                w == "+" || w == "плюс" || w == "прибавить" || w == "сложить" -> { out += Tok.Op('+'); i++ }
                w == "-" || w == "минус" || w == "отнять" || w == "вычесть" -> { out += Tok.Op('-'); i++ }
                w == "*" || w == "x" || w == "х" && out.lastOrNull() is Tok.Num -> { out += Tok.Op('*'); i++ }
                w in setOf("умножить", "умножь", "помножить", "умноженное", "умножено") -> {
                    out += Tok.Op('*'); i += if (next == "на") 2 else 1
                }
                w == "/" -> { out += Tok.Op('/'); i++ }
                w in setOf("разделить", "раздели", "поделить", "подели", "делить", "деленное", "разделенное") -> {
                    out += Tok.Op('/'); i += if (next == "на") 2 else 1
                }
                w == "в" && next == "квадрате" -> { out += Tok.Square; i += 2 }
                (w == "процентов" || w == "процента" || w == "процент") && next == "от" -> { out += Tok.PercentOf; i += 2 }
                else -> {
                    val (value, used) = number(words, i) ?: return null
                    out += Tok.Num(value)
                    i += used
                }
            }
        }
        return out
    }

    /** Число с позиции [start]: «двести тридцать», «2 тысячи 500», «12.5». */
    private fun number(words: List<String>, start: Int): Pair<BigDecimal, Int>? {
        words[start].toBigDecimalOrNull()?.let { d ->
            var value = d
            var used = 1
            when (words.getOrNull(start + 1)) {
                in THOUSAND -> { value = value.multiply(BigDecimal(1000)); used++ }
                in MILLION -> { value = value.multiply(BigDecimal(1_000_000)); used++ }
            }
            return value to used
        }
        var total = 0L
        var group = 0L
        var i = start
        var any = false
        while (i < words.size) {
            val w = words[i]
            when {
                w in HUNDREDS -> group += HUNDREDS.getValue(w)
                w in TENS -> group += TENS.getValue(w)
                w in UNITS -> group += UNITS.getValue(w)
                w in THOUSAND -> { total += (if (group == 0L) 1 else group) * 1000; group = 0 }
                w in MILLION -> { total += (if (group == 0L) 1 else group) * 1_000_000; group = 0 }
                else -> break
            }
            any = true
            i++
        }
        return if (any) BigDecimal(total + group) to (i - start) else null
    }

    private fun compute(toks: List<Tok>): BigDecimal {
        // Сначала постфиксы и «X процентов от Y», затем × ÷, затем + −.
        val flat = ArrayList<Tok>()
        var i = 0
        while (i < toks.size) {
            val t = toks[i]
            when {
                t is Tok.Square -> {
                    val last = flat.removeAt(flat.lastIndex) as Tok.Num
                    flat += Tok.Num(last.v.multiply(last.v))
                }
                t is Tok.PercentOf -> {
                    val pct = flat.removeAt(flat.lastIndex) as Tok.Num
                    val base = toks[i + 1] as Tok.Num
                    flat += Tok.Num(base.v.multiply(pct.v).divide(BigDecimal(100), 10, RoundingMode.HALF_UP))
                    i++
                }
                else -> flat += t
            }
            i++
        }
        require(flat.size % 2 == 1 && flat.first() is Tok.Num)
        val terms = ArrayList<Tok>()
        terms += flat[0]
        var j = 1
        while (j < flat.size) {
            val op = (flat[j] as Tok.Op).op
            val rhs = (flat[j + 1] as Tok.Num).v
            if (op == '*' || op == '/') {
                val lhs = (terms.removeAt(terms.lastIndex) as Tok.Num).v
                terms += Tok.Num(if (op == '*') lhs.multiply(rhs) else lhs.divide(rhs, 10, RoundingMode.HALF_UP))
            } else {
                terms += flat[j]; terms += flat[j + 1]
            }
            j += 2
        }
        var acc = (terms[0] as Tok.Num).v
        var k = 1
        while (k < terms.size) {
            val op = (terms[k] as Tok.Op).op
            val rhs = (terms[k + 1] as Tok.Num).v
            acc = if (op == '+') acc.add(rhs) else acc.subtract(rhs)
            k += 2
        }
        return acc
    }

    private fun format(v: BigDecimal): String {
        val r = v.setScale(4, RoundingMode.HALF_UP).stripTrailingZeros()
        val plain = r.toPlainString()
        return plain.replace('.', ',')
    }
}
