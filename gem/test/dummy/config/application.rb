# frozen_string_literal: true

require_relative "boot"

require "rails"
require "active_model/railtie"
require "active_record/railtie"
require "active_job/railtie"
require "action_controller/railtie"

Bundler.require(*Rails.groups)
require "solid_mcp"

module Dummy
  class Application < Rails::Application
    config.load_defaults 8.1
    config.root = File.expand_path("..", __dir__)
    # As in production: app/mcp loads at boot, not under whichever profile reads first
    config.eager_load = true
    config.secret_key_base = "solid_mcp-dummy-#{'x' * 48}"
    config.logger = Logger.new($stdout, level: :warn)
    config.action_mcp.name = "SolidMCP Dummy"
  end
end
