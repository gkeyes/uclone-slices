package com.uclone.slices.v2.update

import java.io.ByteArrayOutputStream
import java.net.URI
import java.util.Properties
import java.util.concurrent.TimeUnit
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertFails
import kotlin.test.assertFalse
import kotlin.test.assertNull
import kotlin.test.assertTrue
import org.json.JSONArray
import org.json.JSONObject

class StableReleaseTest {
    private val sha = "a".repeat(40)
    private val base = "https://github.com/gkeyes/uclone-slices/releases"
    private val version = "0.3.20"
    private val abc = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"

    private fun fixture(): JSONObject {
        fun asset(name: String) = JSONObject()
            .put("name", name).put("size", 3).put("digest", "sha256:$abc").put("state", "uploaded")
            .put("browser_download_url", "$base/download/v$version/$name")
        return JSONObject().put("tag_name", "v$version").put("html_url", "$base/tag/v$version")
            .put("prerelease", false).put("draft", false).put("published_at", "2026-12-15T00:00:00Z")
            .put(
                "assets",
                JSONArray().put(asset("uclone-slices-kernelsu-$version-$sha.zip"))
                    .put(asset("uclone-slices-manager-$version-$sha.apk"))
                    .put(asset("SHA256SUMS.txt")).put(asset("update.json")),
            )
    }

    @Test fun stableOnlyAndNumericOrdering() {
        val release = StableRelease.parse(fixture().toString())
        assertEquals("https://api.github.com/repos/gkeyes/uclone-slices/releases/latest", LATEST_URL)
        assertEquals(UpdateOffer.Pair, release.offer("0.3.9", "0.3.19"))
        assertEquals(UpdateOffer.Pair, release.offer("0.3.19", null))
        assertEquals(UpdateOffer.App, release.offer("0.3.19", version))
        assertEquals(UpdateOffer.Module, release.offer(version, "0.3.19"))
        assertEquals(UpdateOffer.Current, release.offer(version, version))
        assertEquals(UpdateOffer.Ahead, release.offer("0.4.0", version))
        assertEquals(UpdateOffer.Ahead, release.offer("0.3.18", "0.3.21"))
        assertEquals(UpdateOffer.UnverifiedModule, release.offer(version, null))
        assertFalse(release.offer(version, "").notifyUser)
        for (name in listOf("0.3.20-rc1", "0.3.20+ci", "0.3.20.1", "00.3.20", "-1.2.3", "1.2147483648.0")) {
            assertNull(StableVersion.parse(name))
            assertFails { StableRelease.parse(fixture().toString().replace(version, name)) }
        }
        for (bad in listOf(
            fixture().put("draft", true), fixture().put("prerelease", true),
            fixture().put("published_at", JSONObject.NULL), fixture().put("prerelease", "false"),
            fixture().put("tag_name", version), fixture().put("html_url", "https://example.org/"),
        )) assertFails { StableRelease.parse(bad.toString()) }
    }

    @Test fun rejectMissingDuplicateMixedOrForeignAssets() {
        fun reject(change: (JSONArray) -> Unit) {
            val data = fixture()
            change(data.getJSONArray("assets"))
            assertFails { StableRelease.parse(data.toString()) }
        }
        reject { it.remove(0) }
        reject { it.put(it.getJSONObject(1)) }
        reject { it.getJSONObject(0).put("browser_download_url", "https://github.com/other/project") }
        reject { it.getJSONObject(1).put("state", "new") }
        reject { it.getJSONObject(0).remove("digest") }
        reject { it.getJSONObject(0).put("size", 0) }
        reject { it.getJSONObject(0).put("size", "3") }
        reject { it.getJSONObject(0).put("size", 3.5) }
        reject { it.getJSONObject(0).put("size", Long.MAX_VALUE) }
        reject { it.getJSONObject(1).put("digest", "sha256:not-a-digest") }
        assertFails { StableRelease.parse(fixture().toString().replace("$sha.apk", "${"b".repeat(40)}.apk")) }
    }

    @Test fun githubAssetRedirectsStayOnTrustedHttpsHosts() {
        assertTrue(allowedEndpoint(URI(LATEST_URL)))
        assertTrue(allowedEndpoint(URI("https://release-assets.githubusercontent.com/download?x=1")))
        for (url in listOf("http://github.com", "https://github.com:8000/", "https://github.com.example.com/",
            "https://other@github.com/", "file:///data/file", "https://example.com/", "https://github.com/#a")) {
            assertFalse(allowedEndpoint(URI(url)))
        }
    }

    @Test fun neverAcceptTruncationExtraBytesOrBadDigests() {
        val asset = StableRelease.parse(fixture().toString()).apk
        val output = ByteArrayOutputStream()
        asset.verifyAndCopy("abc".byteInputStream(), output)
        assertEquals("abc", output.toString("UTF-8"))
        for (bytes in listOf("a", "abcd", "ABC")) assertFails { asset.verifyAndCopy(bytes.byteInputStream(), null) }
    }

    @Test fun onlyAnUpgradeOfThisAppWithTheInstalledCertificateIsValid() {
        val signing = byteArrayOf(1, 2, 3)
        fun checkApk(
            packageName: String = "com.uclone.slices.v2",
            name: String = version,
            code: Long = 39L,
            signer: ByteArray? = signing.copyOf(),
            installed: ByteArray? = signing,
        ) = verifyManager(packageName, name, version, code, 38L, signer, installed)
        checkApk()
        assertFails { checkApk(packageName = "com.example.app") }
        assertFails { checkApk(name = "0.3.19") }
        assertFails { checkApk(code = 38L) }
        assertFails { checkApk(code = 37L) }
        assertFails { checkApk(signer = byteArrayOf(9)) }
        assertFails { checkApk(signer = null) }
        assertFails { checkApk(signer = null, installed = null) }
    }

    @Test fun requireMatchingKernelSuIdentityBuildCodeAndFeed() {
        val props = Properties().apply {
            setProperty("version", version)
            setProperty("runtimeBuildId", version)
            setProperty("versionCode", "39")
            setProperty("id", "uclone-slices-v2")
            setProperty("updateJson", "$base/latest/download/update.json")
        }
        verifyModule(props, version, 39L)
        for (key in props.stringPropertyNames()) {
            val broken = (props.clone() as Properties).apply { setProperty(key, "mismatch") }
            assertFails { verifyModule(broken, version, 39L) }
        }
    }

    @Test fun autoChecksRespectOptOutDailyLimitAndClockRollback() {
        val day = TimeUnit.DAYS.toMillis(1)
        assertFalse(checkDue(false, 0, day))
        assertTrue(checkDue(true, 0, 1))
        assertFalse(checkDue(true, day, 2 * day - 1))
        assertTrue(checkDue(true, day, 2 * day))
        assertTrue(checkDue(true, day, day - 1))
        assertFalse(ReleaseUpdatesViewModel.enabled, "debug tests must never contact GitHub")
    }
}
