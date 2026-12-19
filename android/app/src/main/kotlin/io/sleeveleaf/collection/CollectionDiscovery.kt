package io.sleeveleaf.collection

import android.content.Context
import android.net.nsd.NsdManager
import android.net.nsd.NsdServiceInfo
import java.net.Inet4Address
import kotlinx.coroutines.channels.Channel
import kotlinx.coroutines.withTimeoutOrNull

internal const val COLLECTION_SERVICE = "_sleeveleaf._tcp."

internal fun manualEndpoint(host: String, port: String): String? {
    if (!port.matches(Regex("[1-9][0-9]{0,4}")) || !host.matches(Regex("[0-9.]{7,15}"))) return null
    return try {
        privateEndpoint("https://$host:$port").toString()
    } catch (_: IllegalArgumentException) {
        null
    }
}

// API 26–33 require the listener API. Resolve serially because older Android
// NSD implementations allow only one outstanding resolution per app.
@Suppress("DEPRECATION")
internal suspend fun discoverDesktops(context: Context): List<String> {
    val manager = context.getSystemService(NsdManager::class.java) ?: return emptyList()
    val found = Channel<NsdServiceInfo>(16)
    val listener = object : NsdManager.DiscoveryListener {
        override fun onDiscoveryStarted(type: String) = Unit
        override fun onDiscoveryStopped(type: String) {
            found.close()
        }
        override fun onStopDiscoveryFailed(type: String, code: Int) = Unit
        override fun onStartDiscoveryFailed(type: String, code: Int) {
            found.close()
        }
        override fun onServiceLost(service: NsdServiceInfo) = Unit
        override fun onServiceFound(service: NsdServiceInfo) {
            if (service.serviceType.trimEnd('.') == COLLECTION_SERVICE.trimEnd('.')) found.trySend(service)
        }
    }
    val endpoints = linkedSetOf<String>()
    try {
        manager.discoverServices(COLLECTION_SERVICE, NsdManager.PROTOCOL_DNS_SD, listener)
        withTimeoutOrNull(4000) {
            while (endpoints.size < 8) {
                val service = found.receiveCatching().getOrNull() ?: break
                val result = Channel<NsdServiceInfo>(1)
                manager.resolveService(
                    service,
                    object : NsdManager.ResolveListener {
                        override fun onResolveFailed(info: NsdServiceInfo, code: Int) {
                            result.close()
                        }
                        override fun onServiceResolved(info: NsdServiceInfo) {
                            result.trySend(info)
                        }
                    }
                )
                val resolved = withTimeoutOrNull(1400) { result.receiveCatching().getOrNull() } ?: continue
                val host = resolved.host as? Inet4Address ?: continue
                manualEndpoint(host.hostAddress.orEmpty(), resolved.port.toString())?.let(endpoints::add)
            }
        }
    } catch (_: SecurityException) {
        throw CollectionPairingFailure(PairingProblem.NETWORK_DENIED)
    } catch (_: IllegalArgumentException) {
        // Discovery can become unavailable if the network disappears.
    } finally {
        found.close()
        runCatching { manager.stopServiceDiscovery(listener) }
    }
    return endpoints.toList()
}
