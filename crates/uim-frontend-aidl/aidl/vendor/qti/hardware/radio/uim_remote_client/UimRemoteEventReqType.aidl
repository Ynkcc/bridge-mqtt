package vendor.qti.hardware.radio.uim_remote_client;
@VintfStability
parcelable UimRemoteEventReqType {
  int event;
  byte[] atr;
  boolean has_wakeupSupport;
  boolean wakeupSupport;
  boolean has_errorCode;
  int errorCode;
  boolean has_transport;
  int transport;
  boolean has_usage;
  int usage;
  boolean has_apdu_timeout;
  int apduTimeout;
  boolean has_disable_all_polling;
  int disableAllPolling;
  boolean has_poll_timer;
  int pollTimer;
}
