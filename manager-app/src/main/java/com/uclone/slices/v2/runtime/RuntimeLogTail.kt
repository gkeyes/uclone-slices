package com.uclone.slices.v2.runtime

enum class RuntimeStartupIssue { Anchor, ModuleMismatch }

/** Previous logs are for manual inspection only, never evidence of the current failure. */
class RuntimeLogTail(val current: String, private val previous: String = "") {
    val text: String
        get() = when {
            previous.isEmpty() -> current
            current.isEmpty() -> previous
            else -> previous.trimEnd() + "\n" + current
        }

    val issue: RuntimeStartupIssue?
        get() {
            val lines = current.lineSequence().map { it.trim() }.filter { it.isNotEmpty() }.toList()
            val start = lines.indexOfLast { it.startsWith("ucloned start ") }
            if (start < 0 || " build=" !in lines[start] || start == lines.lastIndex) return null
            return when (lines.last()) {
                "runtime namespace anchor could not be started; a reboot is required" -> RuntimeStartupIssue.Anchor
                "Error: \"module configuration does not match the executable build\"" -> RuntimeStartupIssue.ModuleMismatch
                else -> null
            }
        }

    internal companion object {
        fun fromOutput(output: String): RuntimeLogTail {
            val boundary = output.indexOf('\u0000')
            if (boundary < 0 || boundary != output.lastIndexOf('\u0000')) {
                return RuntimeLogTail(current = "", previous = output.replace("\u0000", "\n"))
            }
            return RuntimeLogTail(output.substring(boundary + 1), output.substring(0, boundary))
        }
    }
}
