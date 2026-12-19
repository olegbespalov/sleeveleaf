package io.sleeveleaf.collection

import org.junit.Assert.assertEquals
import org.junit.Assert.assertNull
import org.junit.Test

class CollectionDiscoveryTest {
    @Test fun manualAddressAllowsOnlyPrivateIpv4AndValidPorts() {
        assertEquals("https://172.31.0.2:65535", manualEndpoint("172.31.0.2", "65535"))
        for (host in listOf("127.0.0.1", "172.32.0.1", "10.0.0.999", "192.168.01.1", "host", "10.0.0.1/path")) {
            assertNull(manualEndpoint(host, "8766"))
        }
        for (port in listOf("0", "-1", "65536", "123/path", "not a port")) {
            assertNull(manualEndpoint("10.0.0.1", port))
        }
    }
}
