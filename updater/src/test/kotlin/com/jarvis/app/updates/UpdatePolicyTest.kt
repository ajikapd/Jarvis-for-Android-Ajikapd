package com.jarvis.app.updates

import org.junit.Assert.*
import org.junit.Test

class UpdatePolicyTest {
    private fun release(min: Long = 115, enabled: Boolean = true) = UpdateRelease(120, min, "1.4", "https://download.example.com/120.apk", "a".repeat(64), 100, "", "free", "com.jarvis.assistant", "test", enabled, 29, listOf("arm64-v8a"))
    @Test fun versionBoundariesAndNoDowngrade() {
        val r = release()
        fun decision(build: Long) = UpdatePolicy.decide(r, build, 34, listOf("arm64-v8a"))
        assertEquals(UpdateDecision.MANDATORY, decision(114))
        assertEquals(UpdateDecision.OPTIONAL, decision(115))
        assertEquals(UpdateDecision.OPTIONAL, decision(119))
        assertEquals(UpdateDecision.CURRENT, decision(120))
        assertEquals(UpdateDecision.CURRENT, decision(121))
    }
    @Test fun incompatibleDevicesNeverBlocked() {
        assertEquals(UpdateDecision.INCOMPATIBLE, UpdatePolicy.decide(release(), 1, 28, listOf("arm64-v8a")))
        assertEquals(UpdateDecision.INCOMPATIBLE, UpdatePolicy.decide(release(), 1, 34, listOf("x86")))
    }
    @Test fun revokeAndLowerMinimum() {
        assertEquals(UpdateDecision.PAUSED, UpdatePolicy.decide(release(enabled=false), 1, 34, listOf("arm64-v8a")))
        assertEquals(UpdateDecision.OPTIONAL, UpdatePolicy.decide(release(min=100), 114, 34, listOf("arm64-v8a")))
    }
    @Test fun postponeExpiresAndDoesNotOverrideMandatory() {
        assertTrue(UpdatePolicy.postponed(release(), 118, 120, 1000, 1001))
        assertFalse(UpdatePolicy.postponed(release(), 114, 120, 1000, 1001))
        assertFalse(UpdatePolicy.postponed(release(), 118, 119, 1000, 1001))
        assertFalse(UpdatePolicy.postponed(release(), 118, 120, 1000, 1000 + UpdatePolicy.POSTPONE_MS))
        assertFalse(UpdatePolicy.postponed(release(), 118, 120, 1000, 999))
    }
    @Test fun mandatoryExpiresWithoutCacheAuthority() {
        assertFalse(UpdatePolicy.mandatoryFresh(null, 100))
        assertTrue(UpdatePolicy.mandatoryFresh(100, 101))
        assertFalse(UpdatePolicy.mandatoryFresh(100, 99))
        assertFalse(UpdatePolicy.mandatoryFresh(100, 100+UpdatePolicy.BLOCK_TTL_MS))
    }
    @Test fun httpsAllowlistRejectsHostTricksAndPorts() {
        val hosts = setOf("download.example.com")
        assertTrue(UpdatePolicy.allowedUrl("https://download.example.com/a.apk", hosts))
        listOf("http://download.example.com/a", "https://download.example.com.evil/a", "https://evil@download.example.com/a", "https://download.example.com:444/a", "https://download.example.com/a#x").forEach {
            assertFalse(it, UpdatePolicy.allowedUrl(it, hosts))
        }
    }
    @Test fun separateEditionPackageChannelAndArtifact() {
        val r=release()
        assertFalse(r.sameArtifact(r.copy(edition="pro")))
        assertFalse(r.sameArtifact(r.copy(applicationId="com.jarvis.pro")))
        assertFalse(r.sameArtifact(r.copy(channel="stable")))
        assertFalse(r.sameArtifact(r.copy(sha256="b".repeat(64))))
        assertFalse(r.sameArtifact(r.copy(build=121)))
        assertTrue(r.sameArtifact(r.copy(minBuild=120)))
    }
}
