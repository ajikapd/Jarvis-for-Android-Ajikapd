package com.jarvis.app.updates

import org.junit.Assert.*
import org.junit.Test
import org.junit.runner.RunWith
import org.robolectric.RobolectricTestRunner
import org.robolectric.RuntimeEnvironment
import org.robolectric.annotation.Config
import java.io.File

@RunWith(RobolectricTestRunner::class)
@Config(sdk = [29], manifest = Config.NONE)
class ApkVerifierTest {
    private val r=UpdateRelease(120,115,"1.4","https://download.example.com/120.apk","a".repeat(64),4,"", "free","com.jarvis.assistant","test",true,29,listOf("arm64-v8a"))
    @Test fun truncatedDownloadRejectedBeforeInstaller() {
        val file=File(RuntimeEnvironment.getApplication().cacheDir,"short.apk").apply { writeBytes(byteArrayOf(1,2)) }
        val error=assertThrows(IllegalArgumentException::class.java) { ApkVerifier.verify(RuntimeEnvironment.getApplication(),file,r) }
        assertTrue(error.message.orEmpty().contains("Размер"))
        file.delete()
    }
    @Test fun sameSizeCorruptionRejectedBeforePackageInspection() {
        val file=File(RuntimeEnvironment.getApplication().cacheDir,"corrupt.apk").apply { writeBytes(byteArrayOf(1,2,3,4)) }
        val error=assertThrows(IllegalArgumentException::class.java) { ApkVerifier.verify(RuntimeEnvironment.getApplication(),file,r) }
        assertTrue(error.message.orEmpty().contains("SHA-256"))
        file.delete()
    }
}
