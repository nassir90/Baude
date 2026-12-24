package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Test

/** Every language the highlighter knows is still found by its name and by its files' extension, and colours something. */
class HighlightTest {
    private val code = "# Title\n+ added\n[part]\nkey: \"text\"\n\"key\": 12\n<a href=\"b\">\n.c { color: red; }\nselect 12 from t\n"

    @Test fun everyLanguageIsFound() {
        val names = ("python bash c cpp java kotlin js ts go rust swift csharp dart scala json yaml toml ini html css " +
            "scss sql diff markdown").split(' ')
        assertEquals(emptyList<String>(), names.filter { codeSpans(code, lang = it).isEmpty() })
        val files = "py sh c cpp java kt js ts go rs swift cs dart scala json yaml toml ini html css scss sql diff md".split(' ')
        assertEquals(emptyList<String>(), files.filter { codeSpans(code, path = "a/file.$it").isEmpty() })
        assertEquals("the same by either", codeSpans(code, lang = "kotlin"), codeSpans(code, path = "File.kt"))
        assertEquals("one it doesn't know", 0, codeSpans(code, lang = "klingon").size)
    }
}
