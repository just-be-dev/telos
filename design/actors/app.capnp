using Workerd = import "/workerd/workerd.capnp";
const config :Workerd.Config = (
  services = [ (name = "main", worker = .w), (name = "disk", disk = (path = "disk", writable = true)) ],
  sockets = [ ( name = "http", address = "127.0.0.1:8811", http = (), service = "main" ) ]
);
const w :Workerd.Worker = (
  modules = [ (name = "worker", esModule = embed "app.bundle.js") ],
  compatibilityDate = "2026-10-04",
  bindings = [ (name = "Room", durableObjectNamespace = "Room"), (name = "Jobs", durableObjectNamespace = "Jobs"), (name = "Table", durableObjectNamespace = "Table"), (name = "Seat", durableObjectNamespace = "Seat") ],
  durableObjectNamespaces = [ (className = "Room", uniqueKey = "room", enableSql = true), (className = "Jobs", uniqueKey = "jobs", enableSql = true), (className = "Table", uniqueKey = "table", enableSql = true), (className = "Seat", uniqueKey = "seat", enableSql = true) ],
  durableObjectStorage = (localDisk = "disk"),
);
