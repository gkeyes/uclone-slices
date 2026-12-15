package com.uclone.slices.v2.update

import com.uclone.slices.v2.BuildConfig
import java.io.InputStream
import java.io.OutputStream
import java.net.URI
import java.security.MessageDigest
import java.util.Properties
import java.util.concurrent.TimeUnit
import org.json.JSONObject

internal const val REPOSITORY = "gkeyes/uclone-slices"
internal const val LATEST_URL = "https://api.github.com/repos/$REPOSITORY/releases/latest"
private const val RELEASES = "https://github.com/$REPOSITORY/releases"

internal data class StableVersion(val major: Int, val minor: Int, val patch: Int) : Comparable<StableVersion> {
    override fun toString(): String = "$major.$minor.$patch"
    override fun compareTo(other: StableVersion): Int = compareValuesBy(
        this, other, StableVersion::major, StableVersion::minor, StableVersion::patch,
    )

    companion object {
        fun parse(value: String): StableVersion? {
            val parts = value.split('.')
            if (parts.size != 3) return null
            val numbers = parts.map { it.toIntOrNull()?.takeIf { number -> number >= 0 } ?: return null }
            return StableVersion(numbers[0], numbers[1], numbers[2]).takeIf { it.toString() == value }
        }
    }
}

internal enum class UpdateOffer(val app: Boolean, val module: Boolean, val notifyUser: Boolean) {
    Pair(true, true, true),
    App(true, false, true),
    Module(false, true, true),
    UnverifiedModule(false, true, false),
    Current(false, false, false),
    Ahead(false, false, false),
}

internal data class ReleaseAsset(val name: String, val url: String, val size: Long, val sha256: String)

internal data class StableRelease(val version: StableVersion, val apk: ReleaseAsset, val zip: ReleaseAsset) {
    fun offer(managerVersion: String, runningModule: String?): UpdateOffer {
        val manager = StableVersion.parse(managerVersion) ?: return UpdateOffer.Ahead
        val module = runningModule?.let(StableVersion::parse)
        return when {
            manager > version || (module != null && module > version) -> UpdateOffer.Ahead
            manager < version -> if (module == version) UpdateOffer.App else UpdateOffer.Pair
            module == null -> UpdateOffer.UnverifiedModule
            module < version -> UpdateOffer.Module
            else -> UpdateOffer.Current
        }
    }

    companion object {
        // A release is one complete pair, never the first APK/ZIP returned by the API.
        fun parse(json: String): StableRelease {
            val root = JSONObject(json)
            require(root.get("draft") == false && root.get("prerelease") == false)
            require(!root.isNull("published_at") && root.getString("published_at").isNotBlank())
            val tag = root.getString("tag_name")
            val version = requireNotNull(StableVersion.parse(tag.removePrefix("v")))
            require(tag == "v$version" && root.getString("html_url") == "$RELEASES/tag/$tag")
            val list = root.getJSONArray("assets")
            val assets = List(list.length()) { list.getJSONObject(it) }
            fun file(kind: String, extension: String): ReleaseAsset {
                val prefix = "uclone-slices-$kind-$version-"
                val asset = assets.single { it.getString("name").endsWith(extension) }
                val name = asset.getString("name")
                require(name.startsWith(prefix))
                val commit = name.removePrefix(prefix).removeSuffix(extension)
                require(commit.matches(Regex("[a-f0-9]{40}")))
                val url = "$RELEASES/download/$tag/$name"
                require(asset.getString("browser_download_url") == url && asset.getString("state") == "uploaded")
                val rawSize = asset.get("size")
                require(rawSize is Int || rawSize is Long)
                val size = (rawSize as Number).toLong()
                require(size in 1L..MAX_ASSET_BYTES)
                val digest = asset.getString("digest")
                require(digest.matches(Regex("sha256:[a-f0-9]{64}")))
                return ReleaseAsset(name, url, size, digest.substringAfter(':'))
            }
            val apk = file("manager", ".apk")
            val zip = file("kernelsu", ".zip")
            require(apk.name.substringAfterLast('-').removeSuffix(".apk") ==
                zip.name.substringAfterLast('-').removeSuffix(".zip"))
            return StableRelease(version, apk, zip)
        }

        private const val MAX_ASSET_BYTES = 64L * 1024 * 1024
    }
}

internal fun checkDue(enabled: Boolean, last: Long, now: Long): Boolean =
    enabled && (last <= 0 || last > now || now - last >= TimeUnit.DAYS.toMillis(1))

internal fun allowedEndpoint(uri: URI): Boolean = uri.scheme == "https" && uri.port in setOf(-1, 443) &&
    uri.rawUserInfo == null && uri.rawFragment == null && uri.host in setOf(
        "api.github.com", "github.com", "release-assets.githubusercontent.com", "objects.githubusercontent.com",
    )

internal fun ReleaseAsset.verifyAndCopy(input: InputStream, output: OutputStream?, progress: (Long) -> Unit = {}) {
    val digest = MessageDigest.getInstance("SHA-256")
    val chunk = ByteArray(DEFAULT_BUFFER_SIZE)
    var received = 0L
    while (true) {
        val count = input.read(chunk)
        if (count < 0) break
        received += count
        require(received <= size)
        digest.update(chunk, 0, count)
        output?.write(chunk, 0, count)
        progress(received)
    }
    require(received == size && digest.digest().joinToString("") { "%02x".format(it.toInt() and 0xff) } == sha256)
}

internal fun verifyManager(
    packageName: String?,
    versionName: String?,
    expectedVersion: String,
    versionCode: Long,
    installedCode: Long,
    signer: ByteArray?,
    installedSigner: ByteArray?,
) {
    require(packageName == BuildConfig.APPLICATION_ID && versionName == expectedVersion)
    require(versionCode > installedCode)
    require(installedSigner != null && installedSigner.isNotEmpty() && installedSigner.contentEquals(signer))
}

internal fun verifyModule(properties: Properties, version: String, versionCode: Long) {
    require(properties.getProperty("id") == "uclone-slices-v2")
    require(properties.getProperty("version") == version && properties.getProperty("runtimeBuildId") == version)
    require(properties.getProperty("versionCode") == versionCode.toString())
    require(properties.getProperty("updateJson") == "$RELEASES/latest/download/update.json")
}
