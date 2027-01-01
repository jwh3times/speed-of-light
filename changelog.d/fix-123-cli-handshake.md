### Fixed

- Service-backed `sol` commands, including `sol watch`, now stop before sending
  any further requests if the service refuses the handshake, reports a different
  protocol version or sends an unexpected reply. The error tells you to install
  `sol` and `sol-service` from the same release.
