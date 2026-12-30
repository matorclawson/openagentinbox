# Mail transport

Use Settings → Mail & Domains to prepare the public domain, MX and selector. Nonlinear manages the edge, DNS rollout and service profile. OpenPassword holds provider credentials. The application never installs or configures system mail packages.

For this candidate, use disposable fixtures only. The email worker expects a loopback SMTP relay. The email-in worker accepts single-part plain text with trusted envelope metadata. A successful SMTP response means relay acceptance. Full managed LMTP ingress, DNS activation and bounce processing remain unqualified.
