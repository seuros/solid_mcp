# frozen_string_literal: true

require "action_mcp"
require "solid_mcp/version"
require "solid_mcp/configuration"
require "solid_mcp/engine" if defined?(Rails::Engine)

# The Rails side of SolidMCP: the RPC endpoint the Rust edge calls.
module SolidMCP
  RPC_VERSION = 1
  OPERATIONS = %w[describe identify manifest dispatch].freeze

  class Error < StandardError; end

  class << self
    def config
      @config ||= Configuration.new
    end

    def configure
      yield config
    end
  end
end
