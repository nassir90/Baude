package dev.baude.android

import org.junit.Assert.assertEquals
import org.junit.Assert.assertThrows
import org.junit.Test

/** A browser's exported passwords read as Emission reads them (client_core::emission::passwords::parse). */
class BrowserPasswordsTest {
    private fun refused(csv: String) = assertThrows(BrowserPasswords.Refused::class.java) { BrowserPasswords.parse(csv) }.message

    @Test fun chromeAndFirefox() {
        val (chrome, skipped) = BrowserPasswords.parse("\uFEFFname,url,username,password,note\r\n" +
            "x,https://EXAMPLE.org:443/a,alice,\"a,\"\"b\nc\",\r\nx,http://example.org,alice,x,")
        assertEquals(mapOf(("https://example.org" to "alice") to "a,\"b\nc"), chrome)
        assertEquals(1, skipped)
        val (firefox, twice) = BrowserPasswords.parse("\"url\",\"username\",\"password\",\"httpRealm\"\n" +
            "https://x.test:8888,u,old,\nhttps://x.test:8888,u,new,\nhttps://x.test:8888,b,x,")
        assertEquals("new", firefox["https://x.test:8888" to "u"])
        assertEquals(2, firefox.size)
        assertEquals(1, twice)
    }

    @Test fun aFileThatIsntOneSaysWhatItNeeds() {
        assertEquals(Wording.Emission.csvFormat, refused("url,password\nx,p"))
        assertEquals(Wording.Emission.csvFormat, refused(""))
    }
}
