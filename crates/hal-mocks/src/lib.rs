use std::collections::BTreeMap;

pub trait HalService: Send + Sync {
    fn descriptor(&self) -> &'static str;
    fn transact(&self, request: &str) -> String;
}

#[derive(Default)]
pub struct HalRegistry {
    services: BTreeMap<&'static str, Box<dyn HalService>>,
}

impl HalRegistry {
    pub fn register(&mut self, service: impl HalService + 'static) {
        self.services
            .insert(service.descriptor(), Box::new(service));
    }

    pub fn dispatch(&self, descriptor: &str, request: &str) -> Option<String> {
        self.services
            .get(descriptor)
            .map(|service| service.transact(request))
    }

    pub fn descriptors(&self) -> impl Iterator<Item = &'static str> + '_ {
        self.services.keys().copied()
    }
}

#[derive(Default)]
pub struct FingerprintMock;

impl HalService for FingerprintMock {
    fn descriptor(&self) -> &'static str {
        "vendor.oem.hardware.fingerprint"
    }

    fn transact(&self, _request: &str) -> String {
        "unavailable".to_owned()
    }
}

#[derive(Default)]
pub struct FastChargeMock;

impl HalService for FastChargeMock {
    fn descriptor(&self) -> &'static str {
        "vendor.oem.hardware.fastcharge"
    }

    fn transact(&self, _request: &str) -> String {
        "charging-disabled".to_owned()
    }
}

#[derive(Default)]
pub struct CustomSensorsMock;

impl HalService for CustomSensorsMock {
    fn descriptor(&self) -> &'static str {
        "vendor.oem.hardware.sensors"
    }

    fn transact(&self, _request: &str) -> String {
        "no-data".to_owned()
    }
}

pub fn default_registry() -> HalRegistry {
    let mut registry = HalRegistry::default();
    registry.register(FingerprintMock);
    registry.register(FastChargeMock);
    registry.register(CustomSensorsMock);
    registry
}

#[cfg(test)]
mod tests {
    use super::default_registry;

    #[test]
    fn default_registry_serves_oem_stub_interfaces() {
        let registry = default_registry();
        assert_eq!(
            registry.dispatch("vendor.oem.hardware.fingerprint", "authenticate"),
            Some("unavailable".to_owned())
        );
        assert_eq!(
            registry.dispatch("vendor.oem.hardware.fastcharge", "status"),
            Some("charging-disabled".to_owned())
        );
        assert_eq!(
            registry.dispatch("vendor.oem.hardware.sensors", "read"),
            Some("no-data".to_owned())
        );
        assert_eq!(registry.dispatch("missing.service", "call"), None);
    }
}
