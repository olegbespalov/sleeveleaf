use mdns_sd::{IfKind, ServiceDaemon, ServiceInfo};
use std::net::{IpAddr, Ipv4Addr};
use uuid::Uuid;

const SERVICE: &str = "_sleeveleaf._tcp.local.";

pub(super) struct Advertisement {
    daemon: ServiceDaemon,
    name: String,
}

fn service(ip: Ipv4Addr, port: u16) -> mdns_sd::Result<ServiceInfo> {
    // Use a session name, never a persistent device identifier or a credential.
    let name = format!("Sleeveleaf-{}", Uuid::new_v4().simple());
    ServiceInfo::new(
        SERVICE,
        &name,
        &format!("{name}.local."),
        IpAddr::V4(ip),
        port,
        None,
    )
}

impl Advertisement {
    pub fn start(ip: Ipv4Addr, port: u16) -> Option<Self> {
        if !ip.is_private() {
            return None;
        }
        // Direct connections remain available if multicast is blocked.
        let info = service(ip, port).ok()?;
        let advertisement = Self {
            daemon: ServiceDaemon::new().ok()?,
            name: info.get_fullname().to_owned(),
        };
        advertisement.daemon.disable_interface(IfKind::All).ok()?;
        advertisement
            .daemon
            .enable_interface(IfKind::Addr(IpAddr::V4(ip)))
            .ok()?;
        advertisement.daemon.register(info).ok()?;
        Some(advertisement)
    }
}

impl Drop for Advertisement {
    fn drop(&mut self) {
        let _ = self.daemon.unregister(&self.name);
        let _ = self.daemon.shutdown();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_selected_address_and_actual_port_are_advertised() -> anyhow::Result<()> {
        let ip = Ipv4Addr::new(192, 168, 12, 8);
        let info = service(ip, 45909)?;
        assert_eq!(info.get_type(), SERVICE);
        assert_eq!(info.get_port(), 45909);
        assert_eq!(info.get_addresses().len(), 1);
        assert!(info.get_addresses().contains(&IpAddr::V4(ip)));
        assert!(info.get_properties().iter().next().is_none());
        assert_ne!(info.get_fullname(), service(ip, 45909)?.get_fullname());
        Ok(())
    }
}
