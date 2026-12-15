package com.uclone.slices.v2.update

import android.content.Context
import android.content.pm.PackageManager
import androidx.core.content.FileProvider
import com.uclone.slices.v2.BuildConfig
import java.io.ByteArrayOutputStream
import java.io.File
import java.io.IOException
import java.io.InputStream
import java.net.URI
import java.util.Properties
import java.util.zip.ZipFile
import javax.net.ssl.HttpsURLConnection
import kotlinx.coroutines.currentCoroutineContext
import kotlinx.coroutines.ensureActive

internal data class VerifiedPackages(val apk: File?, val module: File?)

class UpdateFileProvider : FileProvider()

/** All transfers run on IO, without root, account data, browser cookies or a GitHub token. */
internal class ReleaseDownloads(context: Context) {
    private val pm = context.packageManager
    private val root = File(context.cacheDir, "release-updates")
    private val verified = File(root, "verified")

    fun latestJson(): String = https(LATEST_URL) { it.boundedBytes(256 * 1024).decodeToString() }

    suspend fun prepare(
        release: StableRelease,
        offer: UpdateOffer,
        onProgress: (Int) -> Unit,
    ): VerifiedPackages {
        require(offer.app || offer.module)
        val context = currentCoroutineContext()
        val assets = listOfNotNull(release.apk.takeIf { offer.app }, release.zip.takeIf { offer.module })
        val total = assets.sumOf { it.size }
        check(verified.isDirectory || verified.mkdirs())
        root.listFiles()?.filter { it.isFile && it.name.startsWith("fetch-") && it.name.endsWith(".part") }
            ?.forEach { it.delete() }
        // Only this private cache can be cleaned; no access to backup or shared storage.
        verified.listFiles()?.filterNot { it.name == release.apk.name || it.name == release.zip.name }
            ?.forEach { it.delete() }
        var completed = 0L
        val files = assets.associateWith { asset ->
            context.ensureActive()
            val file = receive(asset) { bytes ->
                context.ensureActive()
                onProgress(((completed + bytes) * 100 / total).toInt())
            }
            completed += asset.size
            file
        }
        val apk = files[release.apk]
        val module = files[release.zip]
        val version = release.version.toString()
        val versionCode = if (apk != null) verifyApk(apk, version) else {
            require(version == BuildConfig.VERSION_NAME)
            BuildConfig.VERSION_CODE.toLong()
        }
        if (module != null) {
            ZipFile(module).use { zip ->
                val entry = requireNotNull(zip.entries().asSequence().singleOrNull { it.name == "module.prop" })
                val properties = Properties()
                zip.getInputStream(entry).use { properties.load(it.boundedBytes(16 * 1024).inputStream()) }
                verifyModule(properties, version, versionCode)
            }
        }
        return VerifiedPackages(apk, module)
    }

    private fun verifyApk(file: File, version: String): Long {
        val flags = PackageManager.GET_SIGNING_CERTIFICATES
        val info = requireNotNull(pm.getPackageArchiveInfo(file.absolutePath, flags))
        val installed = pm.getPackageInfo(BuildConfig.APPLICATION_ID, flags)
        verifyManager(
            packageName = info.packageName,
            versionName = info.versionName,
            expectedVersion = version,
            versionCode = info.longVersionCode,
            installedCode = installed.longVersionCode,
            signer = info.signingInfo?.apkContentsSigners?.singleOrNull()?.toByteArray(),
            installedSigner = installed.signingInfo?.apkContentsSigners?.singleOrNull()?.toByteArray(),
        )
        return info.longVersionCode
    }

    private fun receive(asset: ReleaseAsset, progress: (Long) -> Unit): File {
        val target = File(verified, asset.name)
        if (target.isFile) {
            // Resume the pair after the APK replacement, rechecking bytes instead of trusting a filename.
            try {
                target.inputStream().use { asset.verifyAndCopy(it, null, progress) }
                return target
            } catch (_: IllegalArgumentException) {
                check(target.delete())
            }
        }
        val temp = File.createTempFile("fetch-", ".part", root)
        try {
            https(asset.url) { input ->
                temp.outputStream().buffered().use { asset.verifyAndCopy(input, it, progress) }
            }
            check(temp.renameTo(target))
            return target
        } finally {
            temp.delete()
        }
    }

    private fun <T> https(url: String, consume: (InputStream) -> T): T {
        var uri = URI(url)
        repeat(5) {
            require(allowedEndpoint(uri))
            val connection = uri.toURL().openConnection() as HttpsURLConnection
            try {
                connection.instanceFollowRedirects = false
                connection.connectTimeout = 15_000
                connection.readTimeout = 30_000
                connection.useCaches = false
                connection.setRequestProperty("User-Agent", "UClone-Slices-Manager")
                when (connection.responseCode) {
                    200 -> return connection.inputStream.use(consume)
                    301, 302, 303, 307, 308 -> uri = uri.resolve(requireNotNull(connection.getHeaderField("Location")))
                    else -> throw IOException("Release source unavailable")
                }
            } finally {
                connection.disconnect()
            }
        }
        throw IOException("Too many redirects")
    }
}

private fun InputStream.boundedBytes(limit: Int): ByteArray {
    val output = ByteArrayOutputStream()
    val buffer = ByteArray(DEFAULT_BUFFER_SIZE)
    while (true) {
        val length = read(buffer)
        if (length < 0) return output.toByteArray()
        require(output.size() + length <= limit)
        output.write(buffer, 0, length)
    }
}
