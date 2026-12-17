# frozen_string_literal: true

require "digest"
require "rack/mock_request"

module SolidMCP
  # Runs one RPC operation against ActionMCP for the caller named by its credentials.
  class Dispatcher
    ListError = Class.new(StandardError)

    STATELESS_VERSION = "2026-07-28"
    PRINCIPAL_SOURCE = "action_mcp"

    # @param request [Hash] the decoded envelope
    # @return [Hash] the reply envelope
    def call(request)
      # A worker thread serves caller after caller: none may see the last one's identity, zone or profile
      ActionMCP::Current.reset
      Time.zone = Time.zone_default
      ActionMCP.thread_profiles.value = nil
      operation = request["operation"]
      reply = { version: RPC_VERSION, operation: operation, request_id: request["request_id"] }
      reply.merge(public_send(operation, request))
    rescue ActionMCP::UnauthorizedError => e
      reply.merge(outcome: "denied", reason: e.message)
    rescue StandardError => e
      Rails.error.report(e, handled: true, severity: :error, context: { solid_mcp: operation })
      reply.merge(outcome: "fault", reason: e.class.name)
    end

    def describe(_request)
      config = ActionMCP.configuration
      {
        outcome: "accepted",
        describe: {
          supported_versions: [ RPC_VERSION ],
          capabilities: OPERATIONS,
          ready: true,
          server_info: config.server_info,
          instructions: config.instructions
        }.compact
      }
    end

    def identify(request)
      session = caller_session(request)
      {
        outcome: "accepted",
        principal: { source: PRINCIPAL_SOURCE, subject: subject },
        manifest_digest: manifest_of(session, request)[:digest]
      }
    end

    def manifest(request)
      manifest = manifest_of(caller_session(request), request)
      { outcome: "accepted", manifest_digest: manifest[:digest], manifest: manifest }
    end

    def dispatch(request)
      message = request["message"]
      raise ArgumentError, "dispatch needs a JSON-RPC message" unless message.is_a?(Hash)

      payload = JSON_RPC::Request.new(id: message["id"], method: message["method"], params: message["params"])
      answer = ActionMCP::Server::StatelessRequest.new(payload, request: rack_request(request),
                                                                mirrored_headers: false).call
      { outcome: "accepted", response: { status: Rack::Utils.status_code(answer.status), body: answer.body } }
    end

    private

    # The Gateway runs on what the client presented, as it does for a direct HTTP request
    def caller_session(request)
      session = ActionMCP::Server::StatelessSession.build(stateless_meta)
      gateway_class = ActionMCP.configuration.gateway_class
      if gateway_class
        gateway = gateway_class.new(rack_request(request))
        gateway.call
        gateway.configure_session(session)
      end
      session
    end

    def subject
      Digest::SHA256.hexdigest(JSON.generate(ActionMCP::Server::RequestState.principal))
    end

    # What the caller sees: tools from the session's registry, the rest as ActionMCP lists them
    def manifest_of(session, request)
      tools = session.registered_tools.filter_map do |tool_class|
        next if tool_class.task_support.to_s == "required"

        definition = tool_class.to_h(protocol_version: STATELESS_VERSION, session: session)
        { definition: definition, asks_for_input: tool_class.asks_for_input? }
      rescue ActionMCP::SchemaResolutionError => e
        Rails.error.report(e, handled: true, severity: :error, context: { tool: tool_class.tool_name })
        nil
      end
      offered = (session.server_capabilities || {}).with_indifferent_access
      manifest = {
        tools: tools,
        prompts: offered[:prompts] ? listed(request, "prompts/list", :prompts) : [],
        resources: offered[:resources] ? listed(request, "resources/list", :resources) : [],
        resource_templates: offered[:resources] ? listed(request, "resources/templates/list", :resourceTemplates) : []
      }
      { digest: "sha256:#{Digest::SHA256.hexdigest(JSON.generate(manifest))}", **manifest }
    end

    # Fresh per session: a Gateway may mutate the capabilities it is given
    def stateless_meta
      {
        ActionMCP::Server::StatelessSession::PROTOCOL_VERSION_META => STATELESS_VERSION,
        ActionMCP::Server::StatelessSession::CLIENT_CAPABILITIES_META => {}
      }
    end

    # Every page of a list, as ActionMCP answers it; a refused page fails the whole manifest
    def listed(request, method, key)
      entries = []
      params = {}
      loop do
        payload = JSON_RPC::Request.new(id: 1, method: method, params: params.merge("_meta" => stateless_meta))
        body = ActionMCP::Server::StatelessRequest.new(payload, request: rack_request(request),
                                                                mirrored_headers: false).call.body
        result = body&.dig(:result)
        raise ListError, "#{method}: #{body&.dig(:error, :message) || 'no result'}" unless result

        entries.concat(Array(result[key]).map { |entry| { definition: entry } })
        cursor = result[:nextCursor]
        break if cursor.nil? || cursor == params["cursor"]

        params = params.merge("cursor" => cursor)
      end
      entries
    end

    def rack_request(request)
      credentials = request["credentials"] || {}
      env = Rack::MockRequest.env_for("/", method: "POST")
      (credentials["headers"] || {}).each do |name, value|
        env["HTTP_#{name.to_s.upcase.tr('-', '_')}"] = value.to_s
      end
      env["REMOTE_ADDR"] = credentials["peer"] if credentials["peer"]
      ActionDispatch::Request.new(env)
    end
  end
end
