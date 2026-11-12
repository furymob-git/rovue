local T = require("harness")

require("modules_test")(T)
require("config_test")(T)
require("util_test")(T)
require("movement_test")(T)
require("tree_test")(T)
require("project_test")(T)
require("actions_test")(T)
require("components_test")(T)
require("integration")(T)

T.run()
